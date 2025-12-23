use crate::config::Config;
use chrono::Utc;
use reqwest::StatusCode as ReqStatus;
use sqlx::{PgPool, Row};
use std::time::Duration;
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

pub fn start_checker(pool: PgPool, config: Config) -> JoinHandle<()> {
    // Interval in minutes
    let interval_min: u64 = std::env::var("MIXID_CHECK_INTERVAL_MIN")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);

    tokio::spawn(async move {
        let client = reqwest::Client::new();
        loop {
            if let Err(e) = run_once(&pool, &config, &client).await {
                error!("mixid_checker run error: {}", e);
            }
            tokio::time::sleep(Duration::from_secs(interval_min * 60)).await;
        }
    })
}

async fn run_once(pool: &PgPool, config: &Config, client: &reqwest::Client) -> anyhow::Result<()> {
    // Determine cutoff for checking (only check users not checked recently)
    let cutoff_minutes: i64 = std::env::var("MIXID_CHECK_CUTOFF_MINUTES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);

    let cutoff = Utc::now() - chrono::Duration::minutes(cutoff_minutes);

    let pg_rows = sqlx::query(
        "SELECT id, mix_access_token, mix_refresh_token, mix_token_expires_at FROM users WHERE mix_access_token IS NOT NULL AND (mix_token_last_checked_at IS NULL OR mix_token_last_checked_at < $1)"
    )
    .bind(cutoff)
    .fetch_all(pool)
    .await?;

    if pg_rows.is_empty() {
        info!("mixid_checker: no users to check");
        return Ok(());
    }

    info!("mixid_checker: checking {} users", pg_rows.len());

    for r in pg_rows {
        let user_id: uuid::Uuid = r.try_get("id")?;
        let token_opt: Option<String> = r.try_get("mix_access_token").ok();
        let refresh_opt: Option<String> = r.try_get("mix_refresh_token").ok();
        let _expires_at_opt: Option<chrono::DateTime<Utc>> = r.try_get("mix_token_expires_at").ok();
        if token_opt.is_none() {
            continue;
        }
        let token = token_opt.unwrap();

        // If token has expiry and is still valid, we can do a direct check
        // Call MIX ID user/me endpoint
        let resp = client
            .get(format!("{}/api/v1/user/me", config.mix_id_api_url))
            .header("Authorization", format!("Bearer {}", token))
            .send()
            .await;

        match resp {
            Ok(rsp) => {
                if rsp.status() == ReqStatus::OK {
                    // update last checked
                    let _ = sqlx::query("UPDATE users SET mix_token_last_checked_at = $1, updated_at = $2 WHERE id = $3")
                        .bind(Utc::now())
                        .bind(Utc::now())
                        .bind(user_id)
                        .execute(pool)
                        .await;
                } else if rsp.status() == ReqStatus::UNAUTHORIZED
                    || rsp.status() == ReqStatus::FORBIDDEN
                {
                    warn!(
                        "mixid_checker: token invalid for user {} (status {})",
                        user_id,
                        rsp.status()
                    );
                    // Try to refresh using refresh token if available
                    if let Some(rt) = refresh_opt.clone() {
                        match try_refresh_token(pool, config, client, user_id, &rt).await {
                            Ok(true) => {
                                info!("mixid_checker: refreshed token for user {}", user_id);
                                continue; // refreshed, skip invalidation
                            }
                            Ok(false) | Err(_) => {
                                warn!("mixid_checker: refresh failed for user {}", user_id);
                                // fall through to invalidate
                            }
                        }
                    }

                    // Invalidate stored tokens and increment token_version to force logout
                    let _ = sqlx::query("UPDATE users SET mix_access_token = NULL, mix_refresh_token = NULL, mix_token_expires_at = NULL, mix_token_last_checked_at = $1, token_version = token_version + 1, updated_at = $2 WHERE id = $3")
                        .bind(Utc::now())
                        .bind(Utc::now())
                        .bind(user_id)
                        .execute(pool)
                        .await;
                } else {
                    // other statuses - update last_checked to avoid retry storm
                    let _ = sqlx::query("UPDATE users SET mix_token_last_checked_at = $1, updated_at = $2 WHERE id = $3")
                        .bind(Utc::now())
                        .bind(Utc::now())
                        .bind(user_id)
                        .execute(pool)
                        .await;
                    warn!(
                        "mixid_checker: unexpected status {} for user {}",
                        rsp.status(),
                        user_id
                    );
                }
            }
            Err(e) => {
                warn!("mixid_checker: request error for user {}: {}", user_id, e);
                // update last_checked to avoid hammering
                let _ = sqlx::query("UPDATE users SET mix_token_last_checked_at = $1, updated_at = $2 WHERE id = $3")
                    .bind(Utc::now())
                    .bind(Utc::now())
                    .bind(user_id)
                    .execute(pool)
                    .await;
            }
        }
    }

    Ok(())
}

async fn try_refresh_token(
    pool: &PgPool,
    config: &Config,
    client: &reqwest::Client,
    user_id: uuid::Uuid,
    refresh_token: &str,
) -> anyhow::Result<bool> {
    // Ensure client credentials are available
    let client_id = match &config.mix_id_client_id {
        Some(v) if !v.is_empty() => v.clone(),
        _ => return Ok(false),
    };
    let client_secret = match &config.mix_id_client_secret {
        Some(v) if !v.is_empty() => v.clone(),
        _ => return Ok(false),
    };

    // Prepare body - try common names for refresh
    let mut body = serde_json::Map::new();
    body.insert(
        "refresh_token".to_string(),
        serde_json::Value::String(refresh_token.to_string()),
    );
    body.insert("clientId".to_string(), serde_json::Value::String(client_id));
    body.insert(
        "clientSecret".to_string(),
        serde_json::Value::String(client_secret),
    );
    // Some implementations accept refreshToken key
    body.insert(
        "refreshToken".to_string(),
        serde_json::Value::String(refresh_token.to_string()),
    );

    let base = config.mix_id_api_url.trim_end_matches('/');
    let api_root = if base.ends_with("/api") {
        base.to_string()
    } else {
        format!("{}/api", base)
    };

    let primary = format!("{}/auth/oauth/token", base);
    let alt = format!("{}/auth/oauth/token", api_root);

    let mut resp = client
        .post(&primary)
        .json(&body)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("refresh request failed: {e}"))?;

    if resp.status().as_u16() == 404 {
        tracing::warn!(
            "mixid_checker: primary token endpoint 404, trying alt: {}",
            alt
        );
        resp = client
            .post(&alt)
            .json(&body)
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("refresh request failed: {e}"))?;
    }

    if !resp.status().is_success() {
        return Ok(false);
    }

    let token_json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| anyhow::anyhow!("bad json: {}", e))?;
    let access_token = token_json["access_token"].as_str().map(|s| s.to_string());
    let new_refresh = token_json["refresh_token"].as_str().map(|s| s.to_string());
    let expires_in = token_json["expires_in"].as_i64().unwrap_or(0);
    let expires_at = if expires_in > 0 {
        Some(Utc::now() + chrono::Duration::seconds(expires_in))
    } else {
        None
    };

    if let Some(at) = access_token {
        // Update DB
        let _ = sqlx::query("UPDATE users SET mix_access_token = $1, mix_refresh_token = $2, mix_token_expires_at = $3, mix_token_last_checked_at = $4, updated_at = $5 WHERE id = $6")
            .bind(at)
            .bind(new_refresh)
            .bind(expires_at)
            .bind(Utc::now())
            .bind(Utc::now())
            .bind(user_id)
            .execute(pool)
            .await;

        return Ok(true);
    }

    Ok(false)
}
