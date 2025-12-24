mod auth;
mod ml;
mod settings;
mod debug;
mod sync;
mod timesheets;
mod websocket;

use crate::auth::auth_middleware;
use crate::config::Config;
use crate::services::MLService;
use axum::{middleware, response::Json, routing::get, Router};
use redis::Client as RedisClient;
use sqlx::PgPool;

pub use websocket::BroadcastMessage;
pub use websocket::{send_timesheet_update, BroadcastSender};

async fn root() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "message": "Kimai API",
        "version": "0.1.0"
    }))
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

pub fn routes(
    pool: PgPool,
    redis: RedisClient,
    ml_service: MLService,
    config: Config,
    broadcast_tx: BroadcastSender,
) -> Router {
    Router::new()
        .merge(auth::routes(pool.clone(), config.clone()))
        .nest(
            "/api",
            Router::new()
                .merge(timesheets::routes(pool.clone()))
                .merge(debug::routes())
                .merge(settings::routes(pool.clone()))
                .merge(sync::routes(pool.clone(), broadcast_tx.clone()))
                .merge(ml::routes(pool.clone(), redis.clone(), ml_service))
                .merge(websocket::routes(pool.clone(), broadcast_tx.clone()))
                .layer(middleware::from_fn_with_state(
                    (pool.clone(), redis.clone(), config.clone()),
                    auth_middleware,
                )),
        )
        .route("/", get(root))
        .route("/health", get(health))
}
