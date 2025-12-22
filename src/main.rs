mod api;
mod auth;
mod config;
mod db;
mod models;
mod services;
mod sync;
mod utils;

use std::net::SocketAddr;
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;

use crate::config::Config;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Load environment variables
    dotenv::dotenv().ok();

    // Initialize tracing
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    // Load configuration
    let config = Config::from_env()?;
    tracing::info!("Configuration loaded");

    // Initialize database
    let pool = db::init(&config.database_url).await?;
    tracing::info!("Database initialized");

    // Initialize Redis
    let redis_client = redis::Client::open(config.redis_url.as_str())?;
    tracing::info!("Redis client initialized");

    // Initialize services
    let ml_service = services::MLService::new(&config.ml_service_url).await?;
    let kimai_service = services::KimaiService::new();
    let calendar_service = services::CalendarService::new();

    // Create broadcast channel for WebSocket updates
    let (broadcast_tx, _) = tokio::sync::broadcast::channel::<api::BroadcastMessage>(100);

    // Start background sync scheduler
    let sync_service = sync::SyncService::new(
        pool.clone(),
        redis_client.clone(),
        ml_service.clone(),
        kimai_service.clone(),
        calendar_service.clone(),
        config.clone(),
        broadcast_tx.clone(),
    );
    tokio::spawn(async move {
        if let Err(e) = sync_service.start().await {
            tracing::error!("Sync service error: {}", e);
        }
    });
    tracing::info!("Sync service started");

    // Start MIX ID token checker background service
    match crate::services::mixid_checker::start_checker(pool.clone(), config.clone()) {
        _handle => tracing::info!("Mix ID checker started"),
    }

    // Build application
    let app = api::routes(
        pool.clone(),
        redis_client.clone(),
        ml_service.clone(),
        config.clone(),
        broadcast_tx,
    )
    .layer(
        CorsLayer::new()
            .allow_origin(Any)
            .allow_methods(Any)
            .allow_headers(Any),
    )
    .layer(TraceLayer::new_for_http());

    // Start server
    let addr = SocketAddr::from(([0, 0, 0, 0], config.port));
    tracing::info!("Server listening on http://{}", addr);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}
