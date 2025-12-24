use chrono::{Duration, Utc};
use redis::Client as RedisClient;
use sqlx::PgPool;
use sqlx::Row;
use tokio_cron_scheduler::{Job, JobScheduler};
use uuid::Uuid;

use crate::api::BroadcastSender;
use crate::config::Config;
use crate::services::{CalendarService, KimaiService, MLService};

#[allow(dead_code)]
pub struct SyncService {
    pool: PgPool,
    redis: RedisClient,
    ml_service: MLService,
    kimai_service: KimaiService,
    calendar_service: CalendarService,
    config: Config,
    broadcast_tx: BroadcastSender,
}

impl SyncService {
    pub fn new(
        pool: PgPool,
        redis: RedisClient,
        ml_service: MLService,
        kimai_service: KimaiService,
        calendar_service: CalendarService,
        config: Config,
        broadcast_tx: BroadcastSender,
    ) -> Self {
        Self {
            pool,
            redis,
            ml_service,
            kimai_service,
            calendar_service,
            config,
            broadcast_tx,
        }
    }

    pub async fn start(self) -> anyhow::Result<()> {
        let pool = self.pool.clone();
        let broadcast_tx = self.broadcast_tx.clone();
        let scheduler = JobScheduler::new().await?;

        // Run an initial sync at startup asynchronously
        let pool_clone = pool.clone();
        let broadcast_clone = broadcast_tx.clone();
        tokio::spawn(async move {
            tracing::info!("Starting initial sync for all users");
            if let Err(e) = sync_all_users(&pool_clone, &broadcast_clone).await {
                tracing::error!("Initial sync error: {}", e);
            }
        });

        // Schedule sync job every 15 minutes
        scheduler
            .add(Job::new_async("*/15 * * * *", move |_uuid, _l| {
                let pool = pool.clone();
                let broadcast_tx = broadcast_tx.clone();
                Box::pin(async move {
                    tracing::info!("Running scheduled sync");
                    // Sync all users concurrently
                    if let Err(e) = sync_all_users(&pool, &broadcast_tx).await {
                        tracing::error!("Sync error: {}", e);
                    }
                })
            })?)
            .await?;

        scheduler.start().await?;
        Ok(())
    }
}

async fn sync_all_users(pool: &PgPool, broadcast_tx: &BroadcastSender) -> anyhow::Result<()> {
    // Get all users with active settings
    let users = sqlx::query(
        r#"
        SELECT u.id, u.mix_id, s.kimai_api_url, s.kimai_api_key, s.calendar_sync
        FROM users u
        JOIN user_settings s ON u.id = s.user_id
        WHERE s.kimai_api_url IS NOT NULL AND s.kimai_api_url != ''
        "#,
    )
    .fetch_all(pool)
    .await?;

    // Spawn per-user sync tasks concurrently
    let mut handles = Vec::with_capacity(users.len());
    for user in users {
        // Extract owned values from the row so we can move them into the task
        let user_id: Uuid = user.get::<Uuid, _>(0);
        let api_url: String = user.get::<String, _>(2);
        let api_key: String = user.get::<String, _>(3);
        let calendar_sync: Option<serde_json::Value> = user.get::<Option<serde_json::Value>, _>(4);

        let pool = pool.clone();
        let broadcast = broadcast_tx.clone();

        let handle = tokio::spawn(async move {
            if let Err(e) = sync_user_owned(
                &pool,
                user_id,
                api_url,
                api_key,
                calendar_sync,
                &broadcast,
                false,
            )
            .await
            {
                tracing::error!("Error syncing user {}: {}", user_id, e);
            }
        });
        handles.push(handle);
    }

    // Wait for all tasks to complete (they log their own errors)
    for h in handles {
        let _ = h.await;
    }

    Ok(())
}

/// Owned-params version of user sync. Allows running per-user sync in spawned tasks.
async fn sync_user_owned(
    pool: &PgPool,
    user_id: Uuid,
    api_url: String,
    api_key: String,
    calendar_sync: Option<serde_json::Value>,
    broadcast_tx: &BroadcastSender,
    _is_manual: bool,
) -> anyhow::Result<()> {
    use sqlx::Row;

    // Check if this is the first sync (no timesheets in DB)
    let has_existing_data = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM timesheets WHERE user_id = $1 LIMIT 1)",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;

    // Determine date range
    let end_date = Utc::now();
    let start_date = if has_existing_data {
        end_date - Duration::days(30)
    } else {
        end_date - Duration::days(1095)
    };
    let fetch_end_date = if has_existing_data {
        end_date + Duration::days(7)
    } else {
        end_date + Duration::days(30)
    };

    let kimai_service = KimaiService::new();
    let timesheets = kimai_service
        .fetch_timesheets(
            &api_url,
            &api_key,
            &start_date.to_rfc3339(),
            &fetch_end_date.to_rfc3339(),
        )
        .await?;

    let mut updated_count = 0;
    let mut inserted_count = 0;

    for ts in &timesheets {
        let kimai_id = ts["id"].as_i64().unwrap_or(0) as i32;
        let begin = ts["begin"].as_str().unwrap_or("");
        let end = ts["end"].as_str();

        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM timesheets WHERE user_id = $1 AND kimai_id = $2)",
        )
        .bind(user_id)
        .bind(kimai_id)
        .fetch_one(pool)
        .await?;

        let project_id = ts["project"]
            .as_object()
            .and_then(|p| p.get("id").and_then(|v| v.as_i64()))
            .map(|v| v as i32);
        let project_name = ts["project"]
            .as_object()
            .and_then(|p| p.get("name").and_then(|v| v.as_str()))
            .map(|s| s.to_string());
        let activity_id = ts["activity"]
            .as_object()
            .and_then(|a| a.get("id").and_then(|v| v.as_i64()))
            .map(|v| v as i32);
        let activity_name = ts["activity"]
            .as_object()
            .and_then(|a| a.get("name").and_then(|v| v.as_str()))
            .map(|s| s.to_string());
        let description = ts["description"].as_str().map(|s| s.to_string());
        let tags: Vec<String> = ts["tags"]
            .as_array()
            .map(|tags| {
                tags.iter()
                    .filter_map(|t| t.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let duration = ts["duration"].as_i64().unwrap_or(0) as i32;

        if exists {
            sqlx::query(
                r#"
                UPDATE timesheets SET
                    begin = $3::timestamp,
                    "end" = $4::timestamp,
                    duration = $5,
                    project_id = $6,
                    project_name = $7,
                    activity_id = $8,
                    activity_name = $9,
                    description = $10,
                    tags = $11,
                    updated_at = NOW()
                WHERE user_id = $1 AND kimai_id = $2
                "#,
            )
            .bind(user_id)
            .bind(kimai_id)
            .bind(begin)
            .bind(end)
            .bind(duration)
            .bind(project_id)
            .bind(&project_name)
            .bind(activity_id)
            .bind(&activity_name)
            .bind(&description)
            .bind(&tags)
            .execute(pool)
            .await?;
            updated_count += 1;
        } else {
            sqlx::query(
                r#"
                INSERT INTO timesheets (
                    id, user_id, kimai_id, begin, "end", duration,
                    project_id, project_name, activity_id, activity_name,
                    description, tags, created_at, updated_at
                ) VALUES (
                    gen_random_uuid(), $1, $2, $3::timestamp, $4::timestamp, $5,
                    $6, $7, $8, $9, $10, $11, NOW(), NOW()
                )
                "#,
            )
            .bind(user_id)
            .bind(kimai_id)
            .bind(begin)
            .bind(end)
            .bind(duration)
            .bind(project_id)
            .bind(&project_name)
            .bind(activity_id)
            .bind(&activity_name)
            .bind(&description)
            .bind(&tags)
            .execute(pool)
            .await?;
            inserted_count += 1;
        }
    }

    tracing::info!(
        "Sync completed for user {}: {} inserted, {} updated",
        user_id,
        inserted_count,
        updated_count
    );

    // Calendar sync
    if let Some(cal_sync) = calendar_sync {
        if let Some(enabled) = cal_sync.get("enabled").and_then(|v| v.as_bool()) {
            if enabled {
                if let Some(sync_type) = cal_sync.get("syncType").and_then(|v| v.as_str()) {
                    let all_timesheets = sqlx::query(
                        r#"
                        SELECT 
                            kimai_id, begin, "end", duration,
                            project_name, activity_name, description, tags
                        FROM timesheets
                        WHERE user_id = $1
                        ORDER BY begin DESC
                        LIMIT 10000
                        "#,
                    )
                    .bind(user_id)
                    .fetch_all(pool)
                    .await?;

                    let timesheets_json: Vec<serde_json::Value> = all_timesheets.iter().map(|row| {
                        use sqlx::Row;
                        serde_json::json!({
                            "kimai_id": row.get::<i32, _>("kimai_id"),
                            "begin": row.get::<chrono::DateTime<chrono::Utc>, _>("begin").to_rfc3339(),
                            "end": row.get::<Option<chrono::DateTime<chrono::Utc>>, _>("end").map(|d| d.to_rfc3339()),
                            "duration": row.get::<i32, _>("duration"),
                            "project_name": row.get::<Option<String>, _>("project_name"),
                            "activity_name": row.get::<Option<String>, _>("activity_name"),
                            "description": row.get::<Option<String>, _>("description"),
                            "tags": row.get::<Vec<String>, _>("tags"),
                        })
                    }).collect();

                    let calendar_service = CalendarService::new();
                    if let Err(e) = calendar_service
                        .sync_calendar(sync_type, &cal_sync, &timesheets_json)
                        .await
                    {
                        tracing::warn!("Calendar sync error for user {}: {}", user_id, e);
                    } else {
                        tracing::info!("Calendar sync completed for user {}", user_id);
                    }
                }
            }
        }
    }

    // Update sync state
    let sync_state_exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sync_states WHERE user_id = $1)",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;

    if sync_state_exists {
        sqlx::query(
            "UPDATE sync_states SET last_kimai_sync = NOW(), sync_status = 'idle', updated_at = NOW() WHERE user_id = $1"
        )
        .bind(user_id)
        .execute(pool)
        .await?;
    } else {
        let sync_state_id = Uuid::new_v4();
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO sync_states (id, user_id, last_kimai_sync, sync_status, created_at, updated_at) VALUES ($1, $2, $3, 'idle', $3, $3)"
        )
        .bind(sync_state_id)
        .bind(user_id)
        .bind(now)
        .execute(pool)
        .await?;
    }

    // Send update via WebSocket (display range)
    let display_start = Utc::now() - Duration::days(30);
    let display_end = Utc::now() + Duration::days(7);

    let display_timesheets = sqlx::query(
        r#"
        SELECT 
            kimai_id, begin, "end", duration,
            project_id, project_name, activity_id, activity_name,
            description, tags
        FROM timesheets
        WHERE user_id = $1 AND begin >= $2 AND begin <= $3
        ORDER BY begin DESC
        "#,
    )
    .bind(user_id)
    .bind(display_start)
    .bind(display_end)
    .fetch_all(pool)
    .await?;

    let timesheets_json: Vec<serde_json::Value> = display_timesheets.iter().map(|row| {
        use sqlx::Row;
        serde_json::json!({
            "id": row.get::<i32, _>("kimai_id"),
            "begin": row.get::<chrono::DateTime<chrono::Utc>, _>("begin").to_rfc3339(),
            "end": row.get::<Option<chrono::DateTime<chrono::Utc>>, _>("end").map(|d| d.to_rfc3339()),
            "duration": row.get::<i32, _>("duration"),
            "project": {
                "id": row.get::<Option<i32>, _>("project_id"),
                "name": row.get::<Option<String>, _>("project_name")
            },
            "activity": {
                "id": row.get::<Option<i32>, _>("activity_id"),
                "name": row.get::<Option<String>, _>("activity_name")
            },
            "description": row.get::<Option<String>, _>("description"),
            "tags": row.get::<Vec<String>, _>("tags"),
        })
    }).collect();

    crate::api::send_timesheet_update(broadcast_tx, user_id, timesheets_json);

    Ok(())
}

pub(crate) async fn sync_user(
    pool: &PgPool,
    user: &sqlx::postgres::PgRow,
    broadcast_tx: &BroadcastSender,
    _is_manual: bool,
) -> anyhow::Result<()> {
    use sqlx::Row;
    let user_id: Uuid = user.get::<Uuid, _>(0);
    let api_url: String = user.get::<String, _>(2);
    let api_key: String = user.get::<String, _>(3);

    // Check if this is the first sync (no timesheets in DB)
    let has_existing_data = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM timesheets WHERE user_id = $1 LIMIT 1)",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;

    // Determine date range based on whether it's first sync
    let end_date = Utc::now();
    let start_date = if has_existing_data {
        // Subsequent syncs: 1 month back, 1 week forward
        end_date - Duration::days(30)
    } else {
        // First sync: 3 years back, 1 month forward
        end_date - Duration::days(1095) // 3 years
    };
    let fetch_end_date = if has_existing_data {
        end_date + Duration::days(7) // 1 week forward
    } else {
        end_date + Duration::days(30) // 1 month forward
    };

    let kimai_service = KimaiService::new();
    let timesheets = kimai_service
        .fetch_timesheets(
            &api_url,
            &api_key,
            &start_date.to_rfc3339(),
            &fetch_end_date.to_rfc3339(),
        )
        .await?;

    let mut updated_count = 0;
    let mut inserted_count = 0;

    // Save to database (insert or update)
    for ts in &timesheets {
        let kimai_id = ts["id"].as_i64().unwrap_or(0) as i32;
        let begin = ts["begin"].as_str().unwrap_or("");
        let end = ts["end"].as_str();

        // Check if already exists
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM timesheets WHERE user_id = $1 AND kimai_id = $2)",
        )
        .bind(user_id)
        .bind(kimai_id)
        .fetch_one(pool)
        .await?;

        let project_id = ts["project"]
            .as_object()
            .and_then(|p| p.get("id").and_then(|v| v.as_i64()))
            .map(|v| v as i32);
        let project_name = ts["project"]
            .as_object()
            .and_then(|p| p.get("name").and_then(|v| v.as_str()))
            .map(|s| s.to_string());
        let activity_id = ts["activity"]
            .as_object()
            .and_then(|a| a.get("id").and_then(|v| v.as_i64()))
            .map(|v| v as i32);
        let activity_name = ts["activity"]
            .as_object()
            .and_then(|a| a.get("name").and_then(|v| v.as_str()))
            .map(|s| s.to_string());
        let description = ts["description"].as_str().map(|s| s.to_string());
        let tags: Vec<String> = ts["tags"]
            .as_array()
            .map(|tags| {
                tags.iter()
                    .filter_map(|t| t.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let duration = ts["duration"].as_i64().unwrap_or(0) as i32;

        if exists {
            // Update existing
            sqlx::query(
                r#"
                UPDATE timesheets SET
                    begin = $3::timestamp,
                    "end" = $4::timestamp,
                    duration = $5,
                    project_id = $6,
                    project_name = $7,
                    activity_id = $8,
                    activity_name = $9,
                    description = $10,
                    tags = $11,
                    updated_at = NOW()
                WHERE user_id = $1 AND kimai_id = $2
                "#,
            )
            .bind(user_id)
            .bind(kimai_id)
            .bind(begin)
            .bind(end)
            .bind(duration)
            .bind(project_id)
            .bind(&project_name)
            .bind(activity_id)
            .bind(&activity_name)
            .bind(&description)
            .bind(&tags)
            .execute(pool)
            .await?;
            updated_count += 1;
        } else {
            // Insert new
            sqlx::query(
                r#"
                INSERT INTO timesheets (
                    id, user_id, kimai_id, begin, "end", duration,
                    project_id, project_name, activity_id, activity_name,
                    description, tags, created_at, updated_at
                ) VALUES (
                    gen_random_uuid(), $1, $2, $3::timestamp, $4::timestamp, $5,
                    $6, $7, $8, $9, $10, $11, NOW(), NOW()
                )
                "#,
            )
            .bind(user_id)
            .bind(kimai_id)
            .bind(begin)
            .bind(end)
            .bind(duration)
            .bind(project_id)
            .bind(&project_name)
            .bind(activity_id)
            .bind(&activity_name)
            .bind(&description)
            .bind(&tags)
            .execute(pool)
            .await?;
            inserted_count += 1;
        }
    }

    tracing::info!(
        "Sync completed for user {}: {} inserted, {} updated",
        user_id,
        inserted_count,
        updated_count
    );

    // Sync calendar if enabled
    let calendar_sync = user.get::<Option<serde_json::Value>, _>(4);
    if let Some(cal_sync) = calendar_sync {
        if let Some(enabled) = cal_sync.get("enabled").and_then(|v| v.as_bool()) {
            if enabled {
                if let Some(sync_type) = cal_sync.get("syncType").and_then(|v| v.as_str()) {
                    // Get all timesheets for calendar sync
                    let all_timesheets = sqlx::query(
                        r#"
                        SELECT 
                            kimai_id, begin, "end", duration,
                            project_name, activity_name, description, tags
                        FROM timesheets
                        WHERE user_id = $1
                        ORDER BY begin DESC
                        LIMIT 10000
                        "#,
                    )
                    .bind(user_id)
                    .fetch_all(pool)
                    .await?;

                    // Convert to JSON values
                    let timesheets_json: Vec<serde_json::Value> = all_timesheets.iter()
                        .map(|row| {
                            use sqlx::Row;
                            serde_json::json!({
                                "kimai_id": row.get::<i32, _>("kimai_id"),
                                "begin": row.get::<chrono::DateTime<chrono::Utc>, _>("begin").to_rfc3339(),
                                "end": row.get::<Option<chrono::DateTime<chrono::Utc>>, _>("end").map(|d| d.to_rfc3339()),
                                "duration": row.get::<i32, _>("duration"),
                                "project_name": row.get::<Option<String>, _>("project_name"),
                                "activity_name": row.get::<Option<String>, _>("activity_name"),
                                "description": row.get::<Option<String>, _>("description"),
                                "tags": row.get::<Vec<String>, _>("tags"),
                            })
                        })
                        .collect();

                    let calendar_service = CalendarService::new();
                    if let Err(e) = calendar_service
                        .sync_calendar(sync_type, &cal_sync, &timesheets_json)
                        .await
                    {
                        tracing::warn!("Calendar sync error for user {}: {}", user_id, e);
                    } else {
                        tracing::info!("Calendar sync completed for user {}", user_id);
                    }
                }
            }
        }
    }

    // Update or create sync state
    let sync_state_exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sync_states WHERE user_id = $1)",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;

    if sync_state_exists {
        sqlx::query(
            "UPDATE sync_states SET last_kimai_sync = NOW(), sync_status = 'idle', updated_at = NOW() WHERE user_id = $1"
        )
        .bind(user_id)
        .execute(pool)
        .await?;
    } else {
        let sync_state_id = Uuid::new_v4();
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO sync_states (id, user_id, last_kimai_sync, sync_status, created_at, updated_at) VALUES ($1, $2, $3, 'idle', $3, $3)"
        )
        .bind(sync_state_id)
        .bind(user_id)
        .bind(now)
        .execute(pool)
        .await?;
    }

    // Send WebSocket update with new/updated timesheets
    // Get timesheets for the current period (1 month back, 1 week forward for display)
    let display_start = Utc::now() - Duration::days(30);
    let display_end = Utc::now() + Duration::days(7);

    let display_timesheets = sqlx::query(
        r#"
        SELECT 
            kimai_id, begin, "end", duration,
            project_id, project_name, activity_id, activity_name,
            description, tags
        FROM timesheets
        WHERE user_id = $1 AND begin >= $2 AND begin <= $3
        ORDER BY begin DESC
        "#,
    )
    .bind(user_id)
    .bind(display_start)
    .bind(display_end)
    .fetch_all(pool)
    .await?;

    let timesheets_json: Vec<serde_json::Value> = display_timesheets
        .iter()
        .map(|row| {
            use sqlx::Row;
            serde_json::json!({
                "id": row.get::<i32, _>("kimai_id"),
                "begin": row.get::<chrono::DateTime<chrono::Utc>, _>("begin").to_rfc3339(),
                "end": row.get::<Option<chrono::DateTime<chrono::Utc>>, _>("end").map(|d| d.to_rfc3339()),
                "duration": row.get::<i32, _>("duration"),
                "project": {
                    "id": row.get::<Option<i32>, _>("project_id"),
                    "name": row.get::<Option<String>, _>("project_name")
                },
                "activity": {
                    "id": row.get::<Option<i32>, _>("activity_id"),
                    "name": row.get::<Option<String>, _>("activity_name")
                },
                "description": row.get::<Option<String>, _>("description"),
                "tags": row.get::<Vec<String>, _>("tags"),
            })
        })
        .collect();

    // Send update via WebSocket
    crate::api::send_timesheet_update(broadcast_tx, user_id, timesheets_json);

    Ok(())
}
