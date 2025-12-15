use reqwest::Client;
use serde_json::Value;
use chrono::{DateTime, Datelike, Timelike};

#[derive(Clone)]
pub struct MLService {
    client: Client,
    base_url: String,
}

impl MLService {
    pub async fn new(base_url: &str) -> anyhow::Result<Self> {
        Ok(Self {
            client: Client::new(),
            base_url: base_url.to_string(),
        })
    }

    pub async fn predict(
        &self,
        prediction_type: &str,
        timesheets: &[Value],
        settings: &Option<Value>,
        context: &Option<Value>,
    ) -> anyhow::Result<Value> {
        // Prepare input data for ML service
        let input_data = self.prepare_input_data(timesheets, settings, context)?;

        let endpoint = match prediction_type {
            "forecasting" => "/api/predict",
            "anomaly" => "/api/detect-anomalies",
            "recommendation" => "/api/recommendations",
            "productivity" => "/api/productivity",
            _ => return Err(anyhow::anyhow!("Unknown prediction type")),
        };

        let response = self
            .client
            .post(&format!("{}{}", self.base_url, endpoint))
            .json(&input_data)
            .send()
            .await?;

        let result: Value = response.json().await?;
        Ok(result)
    }

    fn prepare_input_data(
        &self,
        timesheets: &[Value],
        settings: &Option<Value>,
        context: &Option<Value>,
    ) -> anyhow::Result<Value> {
        use chrono::DateTime;

        // Convert timesheets to ML format with proper date parsing
        let ml_timesheets: Vec<Value> = timesheets.iter()
            .filter_map(|ts| {
                let begin_str = ts["begin"].as_str()?;
                let begin = DateTime::parse_from_rfc3339(begin_str).ok()?;

                // Extract date components
                let day_of_week = begin.weekday().num_days_from_monday() as i32;
                let hour_of_day = begin.hour() as i32;
                let week_of_year = begin.iso_week().week() as i32;
                let month = begin.month() as i32;
                let year = begin.year() as i32;

                Some(serde_json::json!({
                    "id": ts["kimai_id"].as_i64().unwrap_or(0) as i32,
                    "begin": begin_str,
                    "end": ts["end"].as_str(),
                    "duration": ts["duration"].as_i64().unwrap_or(0) as i32,
                    "project_id": ts["project_id"].as_i64().map(|v| v as i32),
                    "project_name": ts["project_name"].as_str().unwrap_or("").to_string(),
                    "activity_id": ts["activity_id"].as_i64().map(|v| v as i32),
                    "activity_name": ts["activity_name"].as_str().unwrap_or("").to_string(),
                    "description": ts["description"].as_str().map(|s| s.to_string()),
                    "tags": ts["tags"].as_array().map(|arr| {
                        arr.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect::<Vec<String>>()
                    }).unwrap_or_default(),
                    "day_of_week": day_of_week,
                    "hour_of_day": hour_of_day,
                    "week_of_year": week_of_year,
                    "month": month,
                    "year": year,
                }))
            })
            .collect();

        let input = serde_json::json!({
            "timesheets": ml_timesheets,
            "settings": settings.clone().unwrap_or(serde_json::json!({})),
            "context": context.clone().unwrap_or(serde_json::json!({})),
        });

        Ok(input)
    }
}
