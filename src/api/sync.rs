use axum::{extract::State, http::StatusCode, response::Json, routing::post, Extension, Router};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::api::BroadcastSender;
use crate::auth::Claims;
use crate::sync::sync_user;

#[derive(Debug, Serialize)]
pub struct SyncResponse {
    pub status: String,
    pub message: String,
}

pub fn routes(pool: PgPool, broadcast_tx: BroadcastSender) -> Router {
    Router::new()
        .route("/api/sync/trigger", post(trigger_sync))
        .route("/api/sync/status", post(get_sync_status))
        .with_state((pool, broadcast_tx))
}

async fn trigger_sync(
    State((pool, broadcast_tx)): State<(PgPool, BroadcastSender)>,
    Extension(claims): Extension<Claims>,
) -> Result<Json<SyncResponse>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id).map_err(|_| StatusCode::BAD_REQUEST)?;

    // Update sync state
    sqlx::query(
        "UPDATE sync_states SET sync_status = 'syncing', updated_at = NOW() WHERE user_id = $1",
    )
    .bind(user_id)
    .execute(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Get user settings
    let user_row = sqlx::query(
        r#"
        SELECT u.id, u.mix_id, s.kimai_api_url, s.kimai_api_key, s.calendar_sync
        FROM users u
        JOIN user_settings s ON u.id = s.user_id
        WHERE u.id = $1 AND s.kimai_api_url IS NOT NULL AND s.kimai_api_url != ''
        "#,
    )
    .bind(user_id)
    .fetch_optional(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    if let Some(user_row) = user_row {
        // Spawn sync task
        let pool_clone = pool.clone();
        let broadcast_tx_clone = broadcast_tx.clone();
        tokio::spawn(async move {
            if let Err(e) = sync_user(&pool_clone, &user_row, &broadcast_tx_clone, true).await {
                tracing::error!("Manual sync error for user {}: {}", user_id, e);
                // Update sync state to error
                let _ = sqlx::query(
                    "UPDATE sync_states SET sync_status = 'error', updated_at = NOW() WHERE user_id = $1"
                )
                .bind(user_id)
                .execute(&pool_clone)
                .await;
            }
        });
    }

    Ok(Json(SyncResponse {
        status: "triggered".to_string(),
        message: "Sync started".to_string(),
    }))
}

async fn get_sync_status(
    State((pool, _)): State<(PgPool, BroadcastSender)>,
    Extension(claims): Extension<Claims>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id).map_err(|_| StatusCode::BAD_REQUEST)?;

    let sync_state = sqlx::query("SELECT * FROM sync_states WHERE user_id = $1")
        .bind(user_id)
        .fetch_optional(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(serde_json::json!({
        "status": sync_state.map(|_| "synced").unwrap_or("unknown"),
    })))
}
