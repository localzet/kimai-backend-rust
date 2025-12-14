use axum::{
    extract::State,
    http::StatusCode,
    response::Json,
    routing::post,
    Router,
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;
use redis::Client as RedisClient;

use crate::auth::Claims;
use crate::services::MLService;

#[derive(Debug, Deserialize)]
pub struct MLRequest {
    pub prediction_type: String, // "forecasting" | "anomaly" | "recommendation" | "productivity"
    pub context: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct MLResponse {
    pub result: serde_json::Value,
    pub cached: bool,
}

pub fn routes(pool: PgPool, redis: RedisClient, ml_service: MLService) -> Router {
    Router::new()
        .route("/api/ml/predict", post(predict))
        .with_state((pool, redis, ml_service))
}

async fn predict(
    State((pool, redis, ml_service)): State<(PgPool, RedisClient, MLService)>,
    claims: Claims,
    Json(req): Json<MLRequest>,
) -> Result<Json<MLResponse>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id)
        .map_err(|_| StatusCode::BAD_REQUEST)?;

    // Check cache
    let cache_key = format!("ml:{}:{}:{}", user_id, req.prediction_type, 
        serde_json::to_string(&req.context).unwrap_or_default());
    
    let mut conn = redis.get_async_connection().await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    
    let cached: Option<String> = redis::cmd("GET")
        .arg(&cache_key)
        .query_async(&mut conn)
        .await
        .ok();

    if let Some(cached_data) = cached {
        let result: serde_json::Value = serde_json::from_str(&cached_data)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        return Ok(Json(MLResponse {
            result,
            cached: true,
        }));
    }

    // Get user data from database
    let timesheets = sqlx::query(
        "SELECT * FROM timesheets WHERE user_id = $1 ORDER BY begin DESC LIMIT 10000"
    )
    .bind(user_id)
    .fetch_all(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Get user settings
    let settings = sqlx::query(
        "SELECT * FROM user_settings WHERE user_id = $1"
    )
    .bind(user_id)
    .fetch_optional(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Call ML service
    let result = ml_service.predict(&req.prediction_type, &timesheets, &settings, &req.context)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Cache result (1 hour)
    let _: () = redis::cmd("SETEX")
        .arg(&cache_key)
        .arg(3600)
        .arg(serde_json::to_string(&result).unwrap())
        .query_async(&mut conn)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Save to history for learning
    let history_id = Uuid::new_v4();
    sqlx::query(
        r#"
        INSERT INTO ml_history (id, user_id, prediction_type, input_data, output_data, created_at)
        VALUES ($1, $2, $3, $4, $5, NOW())
        "#
    )
    .bind(history_id)
    .bind(user_id)
    .bind(&req.prediction_type)
    .bind(&serde_json::to_value(&req.context).unwrap_or(serde_json::json!({})))
    .bind(&result)
    .execute(&pool)
    .await
    .ok(); // Don't fail if history save fails

    Ok(Json(MLResponse {
        result,
        cached: false,
    }))
}

