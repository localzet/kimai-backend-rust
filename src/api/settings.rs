use crate::auth::Claims;
use crate::models::{UserPreferences, UserSettings};
use axum::{
    extract::{Extension, State},
    http::StatusCode,
    response::Json,
    routing::get,
    Router,
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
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
        .route("/settings", get(get_settings).put(update_settings))
        .with_state(pool)
}

async fn get_settings(
    State(pool): State<PgPool>,
    Extension(claims): Extension<Claims>,
) -> Result<Json<UserSettings>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid_user_id" })),
        )
    })?;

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
) -> Result<Json<UserSettings>, (StatusCode, Json<serde_json::Value>)> {
    let user_id = Uuid::parse_str(&claims.user_id).map_err(|_| StatusCode::BAD_REQUEST)?;

    // Helper to validate Kimai credentials by calling the Kimai API
    async fn validate_kimai_credentials(url: &str, api_key: &str) -> Result<(), String> {
        let url = url.trim_end_matches('/');
        let endpoint = format!("{}/api/users/current", url);
        let client = reqwest::Client::new();
        let res = client
            .get(&endpoint)
            .header("X-AUTH-API-TOKEN", api_key)
            .send()
            .await
            .map_err(|e| format!("network_error: {}", e))?;

        if res.status().is_success() {
            Ok(())
        } else if res.status() == reqwest::StatusCode::UNAUTHORIZED
            || res.status() == reqwest::StatusCode::FORBIDDEN
        {
            Err("invalid_api_key".to_string())
        } else {
            Err(format!("unexpected_status_{}", res.status().as_u16()))
        }
    }

    // Get existing settings or create new
    let existing =
        sqlx::query_as::<_, UserSettings>("SELECT * FROM user_settings WHERE user_id = $1")
            .bind(user_id)
            .fetch_optional(&pool)
            .await
            .map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": "db_error" })),
                )
            })?;

    let now = chrono::Utc::now();

    let settings = if let Some(mut existing) = existing {
        // Update existing
        if let Some(url) = req.kimai_api_url.clone() {
            existing.kimai_api_url = url;
        }
        if let Some(key) = req.kimai_api_key.clone() {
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

        // If kimai url/key were provided (or already exist), validate them before saving
        let candidate_url = existing.kimai_api_url.clone();
        let candidate_key = existing.kimai_api_key.clone();
        if !candidate_url.is_empty() && !candidate_key.is_empty() {
            if let Err(err) = validate_kimai_credentials(&candidate_url, &candidate_key).await {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({ "error": "kimai_validation_failed", "detail": err })),
                ));
            }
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
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "db_error" })),
            )
        })?;

        existing
    } else {
        // Create new
        let id = Uuid::new_v4();
        let default_project_settings = serde_json::json!({});
        let default_prefs = UserPreferences::default();

        // If the request provided kimai credentials, validate them before creating
        if let (Some(url), Some(key)) = (req.kimai_api_url.as_ref(), req.kimai_api_key.as_ref()) {
            if !url.is_empty() && !key.is_empty() {
                if let Err(err) = validate_kimai_credentials(url, key).await {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        Json(
                            serde_json::json!({ "error": "kimai_validation_failed", "detail": err }),
                        ),
                    ));
                }
            }
        }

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
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "db_error" })),
            )
        })?
    };

    Ok(Json(settings))
}
