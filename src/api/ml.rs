use axum::{extract::State, http::StatusCode, response::Json, routing::post, Extension, Router};
use redis::Client as RedisClient;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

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
    Extension(claims): Extension<Claims>,
    Json(req): Json<MLRequest>,
) -> Result<Json<MLResponse>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id).map_err(|_| StatusCode::BAD_REQUEST)?;

    // Check cache
    let cache_key = format!(
        "ml:{}:{}:{}",
        user_id,
        req.prediction_type,
        serde_json::to_string(&req.context).unwrap_or_default()
    );

    let mut conn = redis
        .get_async_connection()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let cached: Option<String> = redis::cmd("GET")
        .arg(&cache_key)
        .query_async(&mut conn)
        .await
        .ok();

    if let Some(cached_data) = cached {
        let result: serde_json::Value =
            serde_json::from_str(&cached_data).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        return Ok(Json(MLResponse {
            result,
            cached: true,
        }));
    }

    // Get user data from database
    let timesheets_rows =
        sqlx::query("SELECT * FROM timesheets WHERE user_id = $1 ORDER BY begin DESC LIMIT 10000")
            .bind(user_id)
            .fetch_all(&pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Convert rows to JSON values
    let timesheets: Vec<serde_json::Value> = timesheets_rows.iter()
        .map(|row| {
            use sqlx::Row;
            serde_json::json!({
                "id": row.get::<uuid::Uuid, _>("id"),
                "kimai_id": row.get::<i32, _>("kimai_id"),
                "begin": row.get::<chrono::DateTime<chrono::Utc>, _>("begin").to_rfc3339(),
                "end": row.get::<Option<chrono::DateTime<chrono::Utc>>, _>("end").map(|d| d.to_rfc3339()),
                "duration": row.get::<i32, _>("duration"),
                "project_id": row.get::<Option<i32>, _>("project_id"),
                "project_name": row.get::<Option<String>, _>("project_name"),
                "activity_id": row.get::<Option<i32>, _>("activity_id"),
                "activity_name": row.get::<Option<String>, _>("activity_name"),
                "description": row.get::<Option<String>, _>("description"),
                "tags": row.get::<Vec<String>, _>("tags"),
            })
        })
        .collect();

    // Get user settings
    let settings_row = sqlx::query("SELECT * FROM user_settings WHERE user_id = $1")
        .bind(user_id)
        .fetch_optional(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let settings = settings_row.map(|row| {
        use sqlx::Row;
        serde_json::json!({
            "kimai_api_url": row.get::<String, _>("kimai_api_url"),
            "rate_per_minute": row.get::<f64, _>("rate_per_minute"),
            "project_settings": row.get::<serde_json::Value, _>("project_settings"),
            "user_preferences": row.get::<Option<serde_json::Value>, _>("user_preferences"),
        })
    });

    // Call ML service
    let result = ml_service
        .predict(&req.prediction_type, &timesheets, &settings, &req.context)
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
        "#,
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
