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
        .route("/api/auth/register", post(register))
        .route("/api/auth/refresh", post(refresh))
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
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO users (id, mix_id, email, created_at, updated_at) VALUES ($1, $2, $3, $4, $5)"
        )
        .bind(user_id)
        .bind(&mix_id)
        .bind(&email)
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

        // Create initial sync state
        let sync_state_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO sync_states (id, user_id, sync_status, created_at, updated_at) VALUES ($1, $2, 'idle', $3, $4)"
        )
        .bind(sync_state_id)
        .bind(user_id)
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .ok(); // Don't fail if sync state creation fails

        User {
            id: user_id,
            mix_id,
            email,
            created_at: now,
            updated_at: now,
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

async fn register(
    State((pool, config)): State<(PgPool, Config)>,
    Json(req): Json<AuthRequest>,
) -> Result<Json<AuthResponse>, StatusCode> {
    // Same as login - find or create user
    login(State((pool, config)), Json(req)).await
}

async fn refresh(
    State((pool, config)): State<(PgPool, Config)>,
    Json(req): Json<AuthRequest>,
) -> Result<Json<AuthResponse>, StatusCode> {
    // Verify token and issue new one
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

    // Find user
    let user = sqlx::query_as::<_, User>(
        "SELECT * FROM users WHERE mix_id = $1"
    )
    .bind(&mix_id)
    .fetch_optional(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)?;

    // Create new JWT token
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
