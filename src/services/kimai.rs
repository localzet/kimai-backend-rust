use reqwest::Client;
use serde_json::Value;

#[derive(Clone)]
pub struct KimaiService {
    client: Client,
}

impl KimaiService {
    pub fn new() -> Self {
        Self {
            client: Client::new(),
        }
    }

    pub async fn fetch_timesheets(
        &self,
        api_url: &str,
        api_key: &str,
        start_date: &str,
        end_date: &str,
    ) -> anyhow::Result<Vec<Value>> {
        let url = format!(
            "{}/api/timesheets?begin={}&end={}",
            api_url, start_date, end_date
        );

        let response = self
            .client
            .get(&url)
            .header("Authorization", format!("Bearer {}", api_key))
            .send()
            .await?;

        let timesheets: Vec<Value> = response.json().await?;
        Ok(timesheets)
    }

    #[allow(dead_code)]
    pub async fn fetch_projects(&self, api_url: &str, api_key: &str) -> anyhow::Result<Vec<Value>> {
        let url = format!("{}/api/projects", api_url);

        let response = self
            .client
            .get(&url)
            .header("Authorization", format!("Bearer {}", api_key))
            .send()
            .await?;

        let projects: Vec<Value> = response.json().await?;
        Ok(projects)
    }

    #[allow(dead_code)]
    async fn unused_placeholder(&self) {}
}
