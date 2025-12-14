use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Timesheet {
    pub id: Uuid,
    pub user_id: Uuid,
    pub kimai_id: i32,
    pub begin: DateTime<Utc>,
    pub end: Option<DateTime<Utc>>,
    pub duration: i32, // minutes
    pub project_id: Option<i32>,
    pub project_name: Option<String>,
    pub activity_id: Option<i32>,
    pub activity_name: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub meta_fields: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateTimesheet {
    pub kimai_id: i32,
    pub begin: DateTime<Utc>,
    pub end: Option<DateTime<Utc>>,
    pub duration: i32,
    pub project_id: Option<i32>,
    pub project_name: Option<String>,
    pub activity_id: Option<i32>,
    pub activity_name: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub meta_fields: Option<serde_json::Value>,
}

