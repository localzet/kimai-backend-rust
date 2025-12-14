use reqwest::Client;
use serde_json::Value;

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

        let response = self.client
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
        // Convert timesheets to ML format
        let ml_timesheets: Vec<Value> = timesheets.iter()
            .map(|ts| {
                serde_json::json!({
                    "id": ts["kimai_id"],
                    "begin": ts["begin"],
                    "end": ts["end"],
                    "duration": ts["duration"],
                    "project_id": ts["project_id"],
                    "project_name": ts["project_name"],
                    "activity_id": ts["activity_id"],
                    "activity_name": ts["activity_name"],
                    "description": ts["description"],
                    "tags": ts["tags"],
                })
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

