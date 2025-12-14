mod auth;
mod timesheets;
mod settings;
mod sync;
mod ml;

use axum::{Router, middleware};
use sqlx::PgPool;
use redis::Client as RedisClient;
use crate::services::MLService;
use crate::config::Config;
use crate::auth::auth_middleware;

pub fn routes(
    pool: PgPool,
    redis: RedisClient,
    ml_service: MLService,
    config: Config,
) -> Router {
    Router::new()
        .merge(auth::routes(pool.clone(), config.clone()))
        .nest(
            "/api",
            Router::new()
                .merge(timesheets::routes(pool.clone()))
                .merge(settings::routes(pool.clone()))
                .merge(sync::routes(pool.clone()))
                .merge(ml::routes(pool.clone(), redis, ml_service))
                .layer(middleware::from_fn(auth_middleware))
        )
        .route("/health", axum::routing::get(|| async { "OK" }))
}

