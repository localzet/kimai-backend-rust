use axum::http::HeaderMap;
use axum::{extract::State, http::StatusCode, response::Json, routing::post, Router};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::auth::{create_token, verify_token};
use crate::config::Config;
use crate::models::User;
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use rand_core::OsRng;

#[derive(Debug, Deserialize)]
pub struct AuthRequest {
    pub mix_id_token: String,
}

#[derive(Debug, Serialize)]
pub struct AuthResponse {
    pub token: String,
    pub user_id: String,
    pub refresh_token: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

async fn create_session(
    pool: &PgPool,
    user_id: uuid::Uuid,
    ip: Option<String>,
    user_agent: Option<String>,
) -> anyhow::Result<String> {
    let refresh_token = Uuid::new_v4().to_string();
    let expires_at = chrono::Utc::now() + chrono::Duration::days(30);

    sqlx::query(
        "INSERT INTO sessions (id, user_id, refresh_token, expires_at, last_used_at, ip_address, user_agent, created_at, updated_at) VALUES (gen_random_uuid(), $1, $2, $3, $4, $5, $6, $7, $8)"
    )
    .bind(user_id)
    .bind(&refresh_token)
    .bind(expires_at)
    .bind(chrono::Utc::now())
    .bind(ip)
    .bind(user_agent)
    .bind(chrono::Utc::now())
    .bind(chrono::Utc::now())
    .execute(pool)
    .await
    .map_err(|e| anyhow::anyhow!("DB error: {e}"))?;

    Ok(refresh_token)
}

pub fn routes(pool: PgPool, config: Config) -> Router {
    Router::new()
        // MIX ID endpoints (legacy) moved under /mixid/* to avoid colliding with local auth
        .route("/api/auth/mixid/login", post(login))
        .route("/api/auth/mixid/register", post(register))
        .route("/api/auth/mixid/exchange", post(mixid_exchange))
        // Local auth: email/password (standard paths)
        .route("/api/auth/login", post(login_local))
        .route("/api/auth/register", post(register_local))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/refresh", post(refresh))
        .route("/api/auth/verify", post(verify))
        .with_state((pool, config))
}

#[derive(Debug, Deserialize)]
pub struct LocalRegisterRequest {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct LocalLoginRequest {
    pub email: String,
    pub password: String,
}

async fn register_local(
    State((pool, config)): State<(PgPool, Config)>,
    Json(req): Json<LocalRegisterRequest>,
) -> Result<Json<AuthResponse>, (StatusCode, Json<serde_json::Value>)> {
    let email = req.email.trim().to_lowercase();
    if email.is_empty() || req.password.len() < 6 {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":"invalid_email_or_password"})),
        ));
    }

    // Check existing by email
    let existing = sqlx::query_as::<_, User>("SELECT * FROM users WHERE LOWER(email) = LOWER($1)")
        .bind(&email)
        .fetch_optional(&pool)
        .await
        .map_err(|e| {
            tracing::error!("register_local: db error: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error":"db_error"})),
            )
        })?;

    if existing.is_some() {
        return Err((
            StatusCode::CONFLICT,
            Json(serde_json::json!({"error":"user_exists"})),
        ));
    }

    // Hash password
    let salt = SaltString::generate(&mut OsRng);
    let argon2 = Argon2::default();
    let password_hash = argon2
        .hash_password(req.password.as_bytes(), &salt)
        .map_err(|e| {
            tracing::error!("register_local: hash error: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error":"hash_failed"})),
            )
        })?
        .to_string();

    // Create user
    let user_id = Uuid::new_v4();
    let now = chrono::Utc::now();
    // Keep mix_id non-empty (legacy) by generating a UUID (no 'local' prefix)
    let mix_id = Uuid::new_v4().to_string();

    sqlx::query("INSERT INTO users (id, mix_id, email, password_hash, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6)")
        .bind(user_id)
        .bind(&mix_id)
        .bind(&email)
        .bind(&password_hash)
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .map_err(|e| {
            tracing::error!("register_local: insert failed: {}", e);
            (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"db_insert_failed"})))
        })?;

    // Create initial sync state
    let sync_state_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO sync_states (id, user_id, sync_status, created_at, updated_at) VALUES ($1, $2, 'idle', $3, $4)",
    )
    .bind(sync_state_id)
    .bind(user_id)
    .bind(now)
    .bind(now)
    .execute(&pool)
    .await
    .ok();

    // Create token
    let token =
        create_token(&user_id.to_string(), &mix_id, 0, &config.jwt_secret).map_err(|e| {
            tracing::error!("register_local: token create failed: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error":"token_failed"})),
            )
        })?;

    let ip = None::<String>;
    let ua = None::<String>;
    let refresh = create_session(&pool, user_id, ip, ua).await.map_err(|e| {
        tracing::error!("register_local: create_session failed: {}", e);
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error":"create_session_failed"})),
        )
    })?;

    Ok(Json(AuthResponse {
        token,
        user_id: user_id.to_string(),
        refresh_token: Some(refresh),
    }))
}

async fn login_local(
    State((pool, config)): State<(PgPool, Config)>,
    Json(req): Json<LocalLoginRequest>,
) -> Result<Json<AuthResponse>, StatusCode> {
    let email = req.email.trim().to_lowercase();

    let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE LOWER(email) = LOWER($1)")
        .bind(&email)
        .fetch_optional(&pool)
        .await
        .map_err(|e| {
            tracing::error!("login_local: db error: {}", e);
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    let user = match user {
        Some(u) => u,
        None => {
            tracing::warn!("login_local: user not found for email {}", &email);
            return Err(StatusCode::UNAUTHORIZED);
        }
    };

    let stored = match user.password_hash.clone() {
        Some(s) => s,
        None => {
            tracing::warn!(
                "login_local: user {} has no password_hash (maybe created via MIX ID)",
                &email
            );
            return Err(StatusCode::UNAUTHORIZED);
        }
    };

    let parsed = PasswordHash::new(&stored).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let argon2 = Argon2::default();

    if argon2
        .verify_password(req.password.as_bytes(), &parsed)
        .is_err()
    {
        tracing::warn!(
            "login_local: password verification failed for user {}",
            &email
        );
        return Err(StatusCode::UNAUTHORIZED);
    }

    // Create token
    let token = create_token(
        &user.id.to_string(),
        &user.mix_id,
        user.token_version,
        &config.jwt_secret,
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let ip = None::<String>;
    let ua = None::<String>;
    let refresh = create_session(&pool, user.id, ip, ua)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(AuthResponse {
        token,
        user_id: user.id.to_string(),
        refresh_token: Some(refresh),
    }))
}

#[derive(Debug, Deserialize)]
pub struct ExchangeRequest {
    pub code: String,
    pub redirect_uri: Option<String>,
}

async fn mixid_exchange(
    State((pool, config)): State<(PgPool, Config)>,
    Json(req): Json<ExchangeRequest>,
) -> Result<Json<AuthResponse>, (StatusCode, Json<serde_json::Value>)> {
    // Ensure backend has client credentials
    let client_id = match &config.mix_id_client_id {
        Some(v) if !v.is_empty() => v.clone(),
        _ => {
            tracing::error!("mixid_exchange: missing MIX_ID_CLIENT_ID in config");
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error":"missing_mix_id_client_id"})),
            ));
        }
    };
    let client_secret = match &config.mix_id_client_secret {
        Some(v) if !v.is_empty() => v.clone(),
        _ => {
            tracing::error!("mixid_exchange: missing MIX_ID_CLIENT_SECRET in config");
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error":"missing_mix_id_client_secret"})),
            ));
        }
    };

    // Exchange code for MIX ID tokens (server-side, using secret)
    let client = reqwest::Client::new();
    let mut body = serde_json::Map::new();
    body.insert(
        "code".to_string(),
        serde_json::Value::String(req.code.clone()),
    );
    body.insert("clientId".to_string(), serde_json::Value::String(client_id));
    body.insert(
        "clientSecret".to_string(),
        serde_json::Value::String(client_secret),
    );
    if let Some(ru) = req.redirect_uri.clone() {
        body.insert("redirectUri".to_string(), serde_json::Value::String(ru));
    }

    // Normalize base and api root: ensure `api_root` ends with single `/api` segment
    let base = config.mix_id_api_url.trim_end_matches('/');
    let api_root = if base.ends_with("/api") {
        base.to_string()
    } else {
        format!("{base}/api")
    };

    // Build candidate token URLs and try primary (base) first, then api_root
    let primary_token_url = format!("{base}/auth/oauth/token");
    let alt_token_url = format!("{api_root}/auth/oauth/token");

    let mut token_resp = client
        .post(&primary_token_url)
        .json(&body)
        .send()
        .await
        .map_err(|e| {
            tracing::error!("mixid_exchange: token exchange request failed: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error":"token_request_failed","detail": format!("{e}") })),
            )
        })?;

    if token_resp.status().as_u16() == 404 {
        tracing::warn!(
            "mixid_exchange: primary token endpoint returned 404, trying alt: {alt_token_url}"
        );
        token_resp = client
            .post(&alt_token_url)
            .json(&body)
            .send()
            .await
            .map_err(|e| {
                tracing::error!("mixid_exchange: alt token exchange request failed: {e}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({"error":"token_request_failed","detail": format!("{e}") })),
                )
            })?;
    }

    if !token_resp.status().is_success() {
        let status = token_resp.status();
        let body_text = token_resp
            .text()
            .await
            .unwrap_or_else(|_| "<no body>".to_string());
        tracing::error!("mixid_exchange: token endpoint returned {status}: {body_text}");
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(
                serde_json::json!({"error":"token_exchange_failed","status": status.as_u16(), "body": body_text}),
            ),
        ));
    }

    let token_json: serde_json::Value = token_resp
        .json()
        .await
        .map_err(|e| {
            tracing::error!("mixid_exchange: failed parsing token response: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"token_response_parse_failed","detail": format!("{e}") })))
        })?;

    let access_token = token_json["access_token"]
        .as_str()
        .ok_or((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":"missing_access_token"})),
        ))?
        .to_string();
    let refresh_token = token_json["refresh_token"].as_str().map(|s| s.to_string());
    let expires_in = token_json["expires_in"].as_i64().unwrap_or(0);
    let expires_at = if expires_in > 0 {
        Some(chrono::Utc::now() + chrono::Duration::seconds(expires_in))
    } else {
        None
    };

    // Now validate/access user info from MIX ID using `api_root` (ensures correct /api prefix)
    let user_resp = client
        .get(format!("{api_root}/v1/user/me"))
        .header("Authorization", format!("Bearer {access_token}"))
        .send()
        .await
        .map_err(|e| {
            tracing::error!("mixid_exchange: user/me request failed: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(
                    serde_json::json!({"error":"user_me_request_failed","detail": format!("{e}") }),
                ),
            )
        })?;

    if !user_resp.status().is_success() {
        let status = user_resp.status();
        let body_text = user_resp
            .text()
            .await
            .unwrap_or_else(|_| "<no body>".to_string());
        tracing::error!("mixid_exchange: user/me returned {}: {}", status, body_text);
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(
                serde_json::json!({"error":"user_me_failed","status": status.as_u16(), "body": body_text}),
            ),
        ));
    }

    // Read response text first to handle empty or non-JSON bodies gracefully
    let user_text = user_resp.text().await.map_err(|e| {
        tracing::error!("mixid_exchange: failed reading user/me response text: {e}");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(
                serde_json::json!({"error":"user_response_read_failed","detail": format!("{e}") }),
            ),
        )
    })?;

    if user_text.trim().is_empty() {
        tracing::error!("mixid_exchange: user/me returned empty body");
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error":"user_response_empty"})),
        ));
    }

    // Try to parse the JSON. If parsing fails (e.g. HTML landing page returned),
    // attempt the alternate base `/v1/user/me` URL as a fallback and include
    // both bodies in the error if still failing.
    let mix_user: serde_json::Value = match serde_json::from_str(&user_text) {
        Ok(v) => v,
        Err(parse_err) => {
            tracing::warn!(
                "mixid_exchange: user/me parse failed, trying alt user endpoint: {parse_err}"
            );

            // Try alternate endpoint built from base (no /api)
            let alt_user_url = format!("{base}/v1/user/me");
            let alt_resp = client
                .get(&alt_user_url)
                .header("Authorization", format!("Bearer {access_token}"))
                .send()
                .await
                .map_err(|e| {
                    tracing::error!("mixid_exchange: alt user/me request failed: {e}");
                    (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"user_me_request_failed","detail": format!("{e}") })))
                })?;

            if !alt_resp.status().is_success() {
                let status = alt_resp.status();
                let alt_body = alt_resp
                    .text()
                    .await
                    .unwrap_or_else(|_| "<no body>".to_string());
                tracing::error!(
                    "mixid_exchange: alt user/me returned {}: {}",
                    status,
                    alt_body
                );
                return Err((
                    StatusCode::UNAUTHORIZED,
                    Json(
                        serde_json::json!({"error":"user_me_failed","status": status.as_u16(), "body": alt_body}),
                    ),
                ));
            }

            let alt_text = alt_resp.text().await.map_err(|e| {
                tracing::error!("mixid_exchange: failed reading alt user/me response text: {e}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({"error":"user_response_read_failed","detail": format!("{e}") })),
                )
            })?;

            // Attempt to parse the alt response. If it fails, return both bodies for debugging.
            match serde_json::from_str(&alt_text) {
                Ok(v) => v,
                Err(alt_parse_err) => {
                    tracing::error!("mixid_exchange: failed parsing both user/me responses: primary_err={parse_err} alt_err={alt_parse_err}");
                    return Err((
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(serde_json::json!({
                            "error":"user_response_parse_failed",
                            "detail_primary": format!("{parse_err}"),
                            "body_primary": user_text,
                            "detail_alt": format!("{alt_parse_err}"),
                            "body_alt": alt_text
                        })),
                    ));
                }
            }
        }
    };

    let mix_id = mix_user["id"]
        .as_str()
        .ok_or((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":"missing_mix_user_id"})),
        ))?
        .to_string();
    let email = mix_user["email"].as_str().map(|s| s.to_string());

    // Find or create user
    // Upsert or create user and store tokens
    let existing = sqlx::query_as::<_, User>("SELECT * FROM users WHERE mix_id = $1")
        .bind(&mix_id)
        .fetch_optional(&pool)
        .await
        .map_err(|e| {
            tracing::error!("mixid_exchange: db error fetching existing user: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error":"db_error_fetch_existing"})),
            )
        })?;

    let user = if let Some(u) = existing {
        // Update stored tokens
        let _ = sqlx::query("UPDATE users SET mix_access_token = $1, mix_refresh_token = $2, mix_token_expires_at = $3, mix_token_last_checked_at = $4, updated_at = $5 WHERE id = $6")
            .bind(access_token)
            .bind(refresh_token)
            .bind(expires_at)
            .bind(chrono::Utc::now())
            .bind(chrono::Utc::now())
            .bind(u.id)
            .execute(&pool)
            .await;

        // Fetch fresh user row
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
            .bind(u.id)
            .fetch_one(&pool)
            .await
            .map_err(|e| {
                tracing::error!("mixid_exchange: db error fetching user row: {}", e);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({"error":"db_error_fetch_user"})),
                )
            })?
    } else {
        // Create new user with tokens
        let user_id = Uuid::new_v4();
        let now = chrono::Utc::now();
        sqlx::query(
            "INSERT INTO users (id, mix_id, email, mix_access_token, mix_refresh_token, mix_token_expires_at, mix_token_last_checked_at, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)"
        )
        .bind(user_id)
        .bind(&mix_id)
        .bind(&email)
        .bind(access_token.clone())
        .bind(refresh_token.clone())
        .bind(expires_at)
        .bind(chrono::Utc::now())
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .map_err(|e| {
            tracing::error!("mixid_exchange: db insert user failed: {}", e);
            (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"db_error_insert_user"})))
        })?;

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

        // Fetch created user
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .map_err(|e| {
                tracing::error!("mixid_exchange: db error fetching created user: {}", e);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({"error":"db_error_fetch_created_user"})),
                )
            })?
    };

    // Create JWT token (include user's token_version)
    let token = create_token(
        &user.id.to_string(),
        &user.mix_id,
        user.token_version,
        &config.jwt_secret,
    )
    .map_err(|e| {
        tracing::error!("mixid_exchange: token creation failed: {}", e);
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error":"token_creation_failed"})),
        )
    })?;

    // Create session and return refresh token
    let ip = None::<String>;
    let ua = None::<String>;
    let refresh = create_session(&pool, user.id, ip, ua).await.map_err(|e| {
        tracing::error!("mixid_exchange: create_session failed: {}", e);
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error":"create_session_failed"})),
        )
    })?;

    Ok(Json(AuthResponse {
        token,
        user_id: user.id.to_string(),
        refresh_token: Some(refresh),
    }))
}

async fn logout(
    State((pool, config)): State<(PgPool, Config)>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, StatusCode> {
    // Read Authorization header
    let auth_header = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .ok_or(StatusCode::UNAUTHORIZED)?;

    if !auth_header.starts_with("Bearer ") {
        return Err(StatusCode::UNAUTHORIZED);
    }

    let token = &auth_header[7..];
    let secret = &config.jwt_secret;
    let claims = verify_token(token, secret).map_err(|_| StatusCode::UNAUTHORIZED)?;

    // Increment token_version to invalidate existing tokens and clear stored MIX ID tokens
    let now = chrono::Utc::now();
    sqlx::query(
        "UPDATE users SET token_version = token_version + 1, mix_access_token = NULL, mix_refresh_token = NULL, mix_token_expires_at = NULL, mix_token_last_checked_at = NULL, updated_at = $1 WHERE id = $2",
    )
    .bind(now)
    .bind(&claims.user_id)
    .execute(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(serde_json::json!({ "success": true })))
}

async fn login(
    State((pool, config)): State<(PgPool, Config)>,
    Json(req): Json<AuthRequest>,
) -> Result<Json<AuthResponse>, StatusCode> {
    // Verify MIX ID token with MIX ID API
    let client = reqwest::Client::new();
    let response = client
        .get(format!("{}/api/v1/user/me", config.mix_id_api_url))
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
    // Upsert or create user and store mix token provided by frontend
    let existing = sqlx::query_as::<_, User>("SELECT * FROM users WHERE mix_id = $1")
        .bind(&mix_id)
        .fetch_optional(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let user = if let Some(u) = existing {
        // Update stored token and last checked
        let _ = sqlx::query("UPDATE users SET mix_access_token = $1, mix_token_last_checked_at = $2, updated_at = $3 WHERE id = $4")
            .bind(req.mix_id_token)
            .bind(chrono::Utc::now())
            .bind(chrono::Utc::now())
            .bind(u.id)
            .execute(&pool)
            .await;

        sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
            .bind(u.id)
            .fetch_one(&pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    } else {
        // Create new user and persist mix token
        let user_id = Uuid::new_v4();
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO users (id, mix_id, email, mix_access_token, mix_token_last_checked_at, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7)"
        )
        .bind(user_id)
        .bind(&mix_id)
        .bind(&email)
        .bind(req.mix_id_token.clone())
        .bind(chrono::Utc::now())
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

        sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    };

    // Create JWT token (include token_version)
    let token = create_token(
        &user.id.to_string(),
        &user.mix_id,
        user.token_version,
        &config.jwt_secret,
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Create session and return refresh token
    let ip = None::<String>;
    let ua = None::<String>;
    let refresh = create_session(&pool, user.id, ip, ua)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(AuthResponse {
        token,
        user_id: user.id.to_string(),
        refresh_token: Some(refresh),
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
    Json(req): Json<RefreshRequest>,
) -> Result<Json<AuthResponse>, StatusCode> {
    // Find session by refresh token
    let session_row = sqlx::query(
        "SELECT id, user_id, expires_at, revoked FROM sessions WHERE refresh_token = $1",
    )
    .bind(&req.refresh_token)
    .fetch_optional(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let sess = match session_row {
        Some(r) => {
            let id: uuid::Uuid = r
                .try_get("id")
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let user_id: uuid::Uuid = r
                .try_get("user_id")
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let expires_at: Option<chrono::DateTime<Utc>> = r.try_get("expires_at").ok();
            let revoked: Option<bool> = r.try_get("revoked").ok();
            // pack into a tuple-like struct for reuse below
            sqlx::types::Json((id, user_id, expires_at, revoked))
        }
        None => return Err(StatusCode::UNAUTHORIZED),
    };

    // destructure our packed session
    let (sess_id, sess_user_id, sess_expires_at, sess_revoked) =
        (sess.0 .0, sess.0 .1, sess.0 .2, sess.0 .3);
    if sess_revoked.unwrap_or(false) {
        return Err(StatusCode::UNAUTHORIZED);
    }

    if let Some(exp) = sess_expires_at {
        if exp < chrono::Utc::now() {
            return Err(StatusCode::UNAUTHORIZED);
        }
    }

    // Get user
    let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
        .bind(sess_user_id)
        .fetch_one(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Issue new access token
    let token = create_token(
        &user.id.to_string(),
        &user.mix_id,
        user.token_version,
        &config.jwt_secret,
    )
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Update session last_used_at
    let _ = sqlx::query("UPDATE sessions SET last_used_at = $1, updated_at = $2 WHERE id = $3")
        .bind(chrono::Utc::now())
        .bind(chrono::Utc::now())
        .bind(sess_id)
        .execute(&pool)
        .await;

    Ok(Json(AuthResponse {
        token,
        user_id: user.id.to_string(),
        refresh_token: Some(req.refresh_token),
    }))
}

async fn verify(
    State((pool, config)): State<(PgPool, Config)>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let auth_header = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .ok_or((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"valid": false, "error": "missing_authorization_header"})),
        ))?;

    if !auth_header.starts_with("Bearer ") {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"valid": false, "error": "malformed_authorization_header"})),
        ));
    }

    let token = &auth_header[7..];

    let claims = verify_token(token, &config.jwt_secret).map_err(|e| {
        tracing::warn!("verify: token verification failed: {}", e);
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"valid": false, "error": "token_verification_failed", "detail": format!("{}", e)})),
        )
    })?;

    // validate user exists and token_version matches DB
    let user_uuid = Uuid::parse_str(&claims.user_id).map_err(|_| {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"valid": false, "error": "invalid_user_id_in_token"})),
        )
    })?;

    let row = sqlx::query_scalar::<_, i32>("SELECT token_version FROM users WHERE id = $1")
        .bind(user_uuid)
        .fetch_optional(&pool)
        .await
        .map_err(|e| {
            tracing::error!("verify: DB error querying token_version: {}", e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"valid": false, "error": "db_error"})),
            )
        })?;

    let db_token_version = match row {
        Some(v) => v,
        None => {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({"valid": false, "error": "user_not_found"})),
            ));
        }
    };

    if db_token_version != claims.token_version {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"valid": false, "error": "token_version_mismatch"})),
        ));
    }

    Ok(Json(
        serde_json::json!({"valid": true, "user_id": claims.user_id, "mix_id": claims.mix_id}),
    ))
}
