use chrono::Utc;
use redis::Client as RedisClient;
use sqlx::PgPool;
use tokio_cron_scheduler::{Job, JobScheduler};
use sqlx::Row;

use crate::config::Config;
use crate::services::{CalendarService, KimaiService, MLService};

pub struct SyncService {
    pool: PgPool,
    redis: RedisClient,
    ml_service: MLService,
    kimai_service: KimaiService,
    calendar_service: CalendarService,
    config: Config,
    scheduler: JobScheduler,
}

impl SyncService {
    pub fn new(
        pool: PgPool,
        redis: RedisClient,
        ml_service: MLService,
        kimai_service: KimaiService,
        calendar_service: CalendarService,
        config: Config,
    ) -> Self {
        let scheduler = JobScheduler::new().await.unwrap();

        Self {
            pool,
            redis,
            ml_service,
            kimai_service,
            calendar_service,
            config,
            scheduler,
        }
    }

    pub async fn start(mut self) -> anyhow::Result<()> {
        let pool = self.pool.clone();

        // Schedule sync job every hour
        self.scheduler
            .add(Job::new_async("0 0 * * * *", move |_uuid, _l| {
                let pool = pool.clone();
                Box::pin(async move {
                    tracing::info!("Running scheduled sync");
                    // Sync all users
                    if let Err(e) = sync_all_users(&pool).await {
                        tracing::error!("Sync error: {}", e);
                    }
                })
            })?)
            .await?;

        self.scheduler.start().await?;
        Ok(())
    }
}

async fn sync_all_users(pool: &PgPool) -> anyhow::Result<()> {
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

    for user in users {
        if let Err(e) = sync_user(pool, &user).await {
            tracing::error!("Error syncing user {}: {}", user.get::<uuid::Uuid, _>(0), e);
        }
    }

    Ok(())
}

async fn sync_user(pool: &PgPool, user: &sqlx::postgres::PgRow) -> anyhow::Result<()> {
    use sqlx::Row;
    let user_id: uuid::Uuid = user.get::<uuid::Uuid, _>(0);
    let api_url: String = user.get::<String, _>(2);
    let api_key: String = user.get::<String, _>(3);

    // Fetch timesheets from Kimai (last 3 months)
    let end_date = Utc::now();
    let start_date = end_date - chrono::Duration::days(90);

    let kimai_service = KimaiService::new();
    let timesheets = kimai_service
        .fetch_timesheets(
            &api_url,
            &api_key,
            &start_date.to_rfc3339(),
            &end_date.to_rfc3339(),
        )
        .await?;

    // Save to database
    for ts in timesheets {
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

        if !exists {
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
            .bind(ts["duration"].as_i64().unwrap_or(0) as i32)
            .bind(
                ts["project"]
                    .as_object()
                    .and_then(|p| p.get("id").and_then(|v| v.as_i64()))
                    .map(|v| v as i32),
            )
            .bind(
                ts["project"]
                    .as_object()
                    .and_then(|p| p.get("name").and_then(|v| v.as_str()))
                    .map(|s| s.to_string()),
            )
            .bind(
                ts["activity"]
                    .as_object()
                    .and_then(|a| a.get("id").and_then(|v| v.as_i64()))
                    .map(|v| v as i32),
            )
            .bind(
                ts["activity"]
                    .as_object()
                    .and_then(|a| a.get("name").and_then(|v| v.as_str()))
                    .map(|s| s.to_string()),
            )
            .bind(ts["description"].as_str().map(|s| s.to_string()))
            .bind(
                ts["tags"]
                    .as_array()
                    .map(|tags| {
                        tags.iter()
                            .filter_map(|t| t.as_str().map(|s| s.to_string()))
                            .collect::<Vec<String>>()
                    })
                    .unwrap_or_default(),
            )
            .execute(pool)
            .await?;
        }
    }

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
        let sync_state_id = uuid::Uuid::new_v4();
        let now = chrono::Utc::now();
        sqlx::query(
            "INSERT INTO sync_states (id, user_id, last_kimai_sync, sync_status, created_at, updated_at) VALUES ($1, $2, $3, 'idle', $3, $3)"
        )
        .bind(sync_state_id)
        .bind(user_id)
        .bind(now)
        .execute(pool)
        .await?;
    }

    Ok(())
}
