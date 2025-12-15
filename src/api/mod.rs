mod auth;
mod ml;
mod settings;
mod sync;
mod timesheets;

use crate::auth::auth_middleware;
use crate::config::Config;
use crate::services::MLService;
use axum::{middleware, response::Json, routing::get, Router};
use redis::Client as RedisClient;
use sqlx::PgPool;

async fn root() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "message": "Kimai API",
        "version": "0.1.0"
    }))
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

pub fn routes(pool: PgPool, redis: RedisClient, ml_service: MLService, config: Config) -> Router {
    Router::new()
        .merge(auth::routes(pool.clone(), config.clone()))
        .nest(
            "/api",
            Router::new()
                .merge(timesheets::routes(pool.clone()))
                .merge(settings::routes(pool.clone()))
                .merge(sync::routes(pool.clone()))
                .merge(ml::routes(pool.clone(), redis, ml_service))
                .layer(middleware::from_fn(auth_middleware)),
        )
        .route("/", get(root))
        .route("/health", get(health))
}
