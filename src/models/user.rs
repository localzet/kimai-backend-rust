use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct User {
    pub id: Uuid,
    pub mix_id: String,
    pub email: Option<String>,
    pub password_hash: Option<String>,
    pub mix_access_token: Option<String>,
    pub mix_refresh_token: Option<String>,
    pub mix_token_expires_at: Option<chrono::DateTime<Utc>>,
    pub mix_token_last_checked_at: Option<chrono::DateTime<Utc>>,
    pub token_version: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct CreateUser {
    pub mix_id: String,
    pub email: Option<String>,
}
