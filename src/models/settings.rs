use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct UserSettings {
    pub id: Uuid,
    pub user_id: Uuid,
    pub kimai_api_url: String,
    pub kimai_api_key: String,
    pub rate_per_minute: f64,
    pub project_settings: serde_json::Value,
    pub excluded_tags: Vec<String>,
    pub calendar_sync: Option<serde_json::Value>,
    pub user_preferences: Option<serde_json::Value>, // Sleep time, weekend preferences, etc.
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserPreferences {
    pub sleep_start_hour: i32,           // 0-23
    pub sleep_end_hour: i32,             // 0-23
    pub no_work_before_sleep_hours: i32, // hours before sleep
    pub work_on_weekends: bool,
    pub project_goals: std::collections::HashMap<i32, f64>, // project_id -> weekly_goal_hours
}

impl Default for UserPreferences {
    fn default() -> Self {
        Self {
            sleep_start_hour: 0,
            sleep_end_hour: 8,
            no_work_before_sleep_hours: 2,
            work_on_weekends: false,
            project_goals: std::collections::HashMap::new(),
        }
    }
}
