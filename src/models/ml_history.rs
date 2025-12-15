use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[allow(dead_code)]
pub struct MLHistory {
    pub id: Uuid,
    pub user_id: Uuid,
    pub prediction_type: String, // "forecasting" | "anomaly" | "recommendation" | "productivity"
    pub input_data: serde_json::Value,
    pub output_data: serde_json::Value,
    pub actual_result: Option<serde_json::Value>, // For learning from errors
    pub created_at: DateTime<Utc>,
}
