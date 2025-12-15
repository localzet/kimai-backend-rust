use axum::{
    extract::State,
    http::StatusCode,
    response::Json,
    routing::{get, put},
    Extension, Router,
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::Claims;
use crate::models::{UserPreferences, UserSettings};
use axum::extract::Extension;
use chrono::Utc;
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateSettingsRequest {
    pub kimai_api_url: Option<String>,
    pub kimai_api_key: Option<String>,
    pub rate_per_minute: Option<f64>,
    pub project_settings: Option<serde_json::Value>,
    pub excluded_tags: Option<Vec<String>>,
    pub calendar_sync: Option<serde_json::Value>,
    pub user_preferences: Option<UserPreferences>,
}

pub fn routes(pool: PgPool) -> Router {
    Router::new()
        .route("/api/settings", get(get_settings).put(update_settings))
        .with_state(pool)
}

async fn get_settings(
    State(pool): State<PgPool>,
    Extension(claims): Extension<Claims>,
) -> Result<Json<UserSettings>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id).map_err(|_| StatusCode::BAD_REQUEST)?;

    let settings =
        sqlx::query_as::<_, UserSettings>("SELECT * FROM user_settings WHERE user_id = $1")
            .bind(user_id)
            .fetch_optional(&pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .ok_or(StatusCode::NOT_FOUND)?;

    Ok(Json(settings))
}

async fn update_settings(
    State(pool): State<PgPool>,
    Extension(claims): Extension<Claims>,
    Json(req): Json<UpdateSettingsRequest>,
) -> Result<Json<UserSettings>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id).map_err(|_| StatusCode::BAD_REQUEST)?;

    // Get existing settings or create new
    let existing =
        sqlx::query_as::<_, UserSettings>("SELECT * FROM user_settings WHERE user_id = $1")
            .bind(user_id)
            .fetch_optional(&pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let now = chrono::Utc::now();

    let settings = if let Some(mut existing) = existing {
        // Update existing
        if let Some(url) = req.kimai_api_url {
            existing.kimai_api_url = url;
        }
        if let Some(key) = req.kimai_api_key {
            existing.kimai_api_key = key;
        }
        if let Some(rate) = req.rate_per_minute {
            existing.rate_per_minute = rate;
        }
        if let Some(project_settings) = req.project_settings {
            existing.project_settings = project_settings;
        }
        if let Some(tags) = req.excluded_tags {
            existing.excluded_tags = tags;
        }
        if let Some(calendar) = req.calendar_sync {
            existing.calendar_sync = Some(calendar);
        }
        if let Some(prefs) = req.user_preferences {
            existing.user_preferences = Some(serde_json::to_value(prefs).unwrap());
        }
        existing.updated_at = now;

        sqlx::query_as::<_, UserSettings>(
            r#"
            UPDATE user_settings SET
                kimai_api_url = $2,
                kimai_api_key = $3,
                rate_per_minute = $4,
                project_settings = $5,
                excluded_tags = $6,
                calendar_sync = $7,
                user_preferences = $8,
                updated_at = $9
            WHERE user_id = $1
            RETURNING *
            "#,
        )
        .bind(user_id)
        .bind(&existing.kimai_api_url)
        .bind(&existing.kimai_api_key)
        .bind(existing.rate_per_minute)
        .bind(&existing.project_settings)
        .bind(&existing.excluded_tags)
        .bind(&existing.calendar_sync)
        .bind(&existing.user_preferences)
        .bind(now)
        .fetch_one(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

        existing
    } else {
        // Create new
        let id = Uuid::new_v4();
        let default_project_settings = serde_json::json!({});
        let default_prefs = UserPreferences::default();

        sqlx::query_as::<_, UserSettings>(
            r#"
            INSERT INTO user_settings (
                id, user_id, kimai_api_url, kimai_api_key, rate_per_minute,
                project_settings, excluded_tags, user_preferences, created_at, updated_at
            ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
            RETURNING *
            "#,
        )
        .bind(id)
        .bind(user_id)
        .bind(req.kimai_api_url.unwrap_or_default())
        .bind(req.kimai_api_key.unwrap_or_default())
        .bind(req.rate_per_minute.unwrap_or(0.0))
        .bind(&default_project_settings)
        .bind(req.excluded_tags.unwrap_or_default())
        .bind(Some(serde_json::to_value(default_prefs).unwrap()))
        .bind(now)
        .bind(now)
        .fetch_one(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    };

    Ok(Json(settings))
}
