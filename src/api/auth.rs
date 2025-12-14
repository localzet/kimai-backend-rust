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
use chrono::Utc;

use crate::auth::create_token;
use crate::config::Config;
use crate::models::User;

#[derive(Debug, Deserialize)]
pub struct AuthRequest {
    pub mix_id_token: String,
}

#[derive(Debug, Serialize)]
pub struct AuthResponse {
    pub token: String,
    pub user_id: String,
}

pub fn routes(pool: PgPool, config: Config) -> Router {
    Router::new()
        .route("/api/auth/login", post(login))
        .route("/api/auth/verify", post(verify))
        .with_state((pool, config))
}

async fn login(
    State((pool, config)): State<(PgPool, Config)>,
    Json(req): Json<AuthRequest>,
) -> Result<Json<AuthResponse>, StatusCode> {
    // Verify MIX ID token with MIX ID API
    let client = reqwest::Client::new();
    let response = client
        .get(&format!("{}/api/v1/user/me", config.mix_id_api_url))
        .header("Authorization", format!("Bearer {}", req.mix_id_token))
        .send()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    if !response.status().is_success() {
        return Err(StatusCode::UNAUTHORIZED);
    }

    let mix_user: serde_json::Value = response
        .json()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let mix_id = mix_user["id"]
        .as_str()
        .ok_or(StatusCode::BAD_REQUEST)?
        .to_string();
    let email = mix_user["email"].as_str().map(|s| s.to_string());

    // Find or create user
    let user = sqlx::query_as::<_, User>(
        "SELECT * FROM users WHERE mix_id = $1"
    )
    .bind(&mix_id)
    .fetch_optional(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let user = if let Some(user) = user {
        user
    } else {
        // Create new user
        let user_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO users (id, mix_id, email) VALUES ($1, $2, $3)"
        )
        .bind(user_id)
        .bind(&mix_id)
        .bind(&email)
        .execute(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

        User {
            id: user_id,
            mix_id,
            email,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        }
    };

    // Create JWT token
    let token = create_token(&user.id.to_string(), &user.mix_id, &config.jwt_secret)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(AuthResponse {
        token,
        user_id: user.id.to_string(),
    }))
}

async fn verify() -> Result<Json<serde_json::Value>, StatusCode> {
    Ok(Json(serde_json::json!({ "valid": true })))
}

