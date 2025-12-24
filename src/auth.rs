use crate::config::Config;
use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::Response,
};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use redis::Client as RedisClient;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub user_id: String,
    pub mix_id: String,
    pub token_version: i32,
    pub exp: usize,
}
pub fn create_token(
    user_id: &str,
    mix_id: &str,
    token_version: i32,
    secret: &str,
) -> anyhow::Result<String> {
    // Short lived access token (1 hour)
    let exp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as usize + 3600; // 1 hour

    let claims = Claims {
        user_id: user_id.to_string(),
        mix_id: mix_id.to_string(),
        token_version,
        exp,
    };

    let token = encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_ref()),
    )?;

    Ok(token)
}

pub fn verify_token(token: &str, secret: &str) -> anyhow::Result<Claims> {
    let token_data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_ref()),
        &Validation::default(),
    )?;

    Ok(token_data.claims)
}

pub async fn auth_middleware(
    State((pool, _redis, _config)): State<(PgPool, RedisClient, Config)>,
    mut req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    // Skip auth for public routes
    let path = req.uri().path();
    if path.starts_with("/api/auth/")
        || path.starts_with("/api/ws")
        || path == "/health"
        || path == "/"
    {
        return Ok(next.run(req).await);
    }

    let auth_header = match req
        .headers()
        .get("Authorization")
        .and_then(|h| h.to_str().ok())
    {
        Some(h) => h,
        None => {
            tracing::warn!(
                "auth_middleware: missing Authorization header for {}",
                req.uri().path()
            );
            return Err(StatusCode::UNAUTHORIZED);
        }
    };

    if !auth_header.starts_with("Bearer ") {
        tracing::warn!(
            "auth_middleware: malformed Authorization header: {}",
            auth_header
        );
        return Err(StatusCode::UNAUTHORIZED);
    }

    let token = &auth_header[7..];
    let secret = std::env::var("JWT_SECRET").unwrap_or_else(|_| {
        let def = "your-secret-key-change-in-production".to_string();
        tracing::warn!("JWT_SECRET not set; using default insecure secret");
        def
    });

    let claims = match verify_token(token, &secret) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("auth_middleware: token verification failed: {}", e);
            return Err(StatusCode::UNAUTHORIZED);
        }
    };

    // Validate token_version against DB to allow server-side invalidation
    let user_uuid = match Uuid::parse_str(&claims.user_id) {
        Ok(u) => u,
        Err(_) => {
            tracing::warn!(
                "auth_middleware: invalid user_id in token: {}",
                &claims.user_id
            );
            return Err(StatusCode::UNAUTHORIZED);
        }
    };

    let row = sqlx::query_scalar::<_, i32>("SELECT token_version FROM users WHERE id = $1")
        .bind(user_uuid)
        .fetch_optional(&pool)
        .await
        .map_err(|e| {
            tracing::error!("auth_middleware: DB error querying token_version: {}", e);
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    let db_token_version = match row {
        Some(v) => v,
        None => {
            tracing::warn!(
                "auth_middleware: user id {} not found in DB",
                &claims.user_id
            );
            return Err(StatusCode::UNAUTHORIZED);
        }
    };

    if db_token_version != claims.token_version {
        tracing::warn!(
            "auth_middleware: token_version mismatch for user {}: jwt={} db={} ",
            &claims.user_id,
            claims.token_version,
            db_token_version
        );
        return Err(StatusCode::UNAUTHORIZED);
    }

    req.extensions_mut().insert(claims);

    Ok(next.run(req).await)
}
