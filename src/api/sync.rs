use axum::{
    extract::State,
    http::StatusCode,
    response::Json,
    routing::post,
    Router,
    Extension,
};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::Claims;

#[derive(Debug, Serialize)]
pub struct SyncResponse {
    pub status: String,
    pub message: String,
}

pub fn routes(pool: PgPool) -> Router {
    Router::new()
        .route("/api/sync/trigger", post(trigger_sync))
        .route("/api/sync/status", post(get_sync_status))
        .with_state(pool)
}

async fn trigger_sync(
    State(pool): State<PgPool>,
    Extension(claims): Extension<Claims>,
) -> Result<Json<SyncResponse>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id)
        .map_err(|_| StatusCode::BAD_REQUEST)?;

    // Update sync state to trigger background sync
    sqlx::query(
        "UPDATE sync_states SET sync_status = 'syncing', updated_at = NOW() WHERE user_id = $1"
    )
    .bind(user_id)
    .execute(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(SyncResponse {
        status: "triggered".to_string(),
        message: "Sync started".to_string(),
    }))
}

async fn get_sync_status(
    State(pool): State<PgPool>,
    Extension(claims): Extension<Claims>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id)
        .map_err(|_| StatusCode::BAD_REQUEST)?;

    let sync_state = sqlx::query(
        "SELECT * FROM sync_states WHERE user_id = $1"
    )
    .bind(user_id)
    .fetch_optional(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(serde_json::json!({
        "status": sync_state.map(|_| "synced").unwrap_or("unknown"),
    })))
}

