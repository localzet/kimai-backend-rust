use serde::{Deserialize, Serialize};
use std::env;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub database_url: String,
    pub redis_url: String,
    pub ml_service_url: String,
    pub port: u16,
    pub mix_id_api_url: String,
    pub mix_id_api_key: String,
    pub mix_id_client_id: Option<String>,
    pub mix_id_client_secret: Option<String>,
    pub jwt_secret: String,
    pub minio_endpoint: Option<String>,
    pub minio_access_key: Option<String>,
    pub minio_secret_key: Option<String>,
    pub minio_bucket: Option<String>,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Config {
            database_url: env::var("DATABASE_URL").unwrap_or_else(|_| {
                "postgresql://postgres:postgres@localhost:5432/kimai_backend".to_string()
            }),
            redis_url: env::var("REDIS_URL")
                .unwrap_or_else(|_| "redis://localhost:6379".to_string()),
            ml_service_url: env::var("ML_SERVICE_URL")
                .unwrap_or_else(|_| "http://localhost:8000".to_string()),
            port: env::var("PORT")
                .unwrap_or_else(|_| "3000".to_string())
                .parse()
                .unwrap_or(3000),
            mix_id_api_url: env::var("MIX_ID_API_URL")
                .unwrap_or_else(|_| "https://api.mixid.localzet.com".to_string()),
            mix_id_api_key: env::var("MIX_ID_API_KEY").unwrap_or_else(|_| "".to_string()),
            mix_id_client_id: env::var("MIX_ID_CLIENT_ID").ok(),
            mix_id_client_secret: env::var("MIX_ID_CLIENT_SECRET").ok(),
            jwt_secret: env::var("JWT_SECRET")
                .unwrap_or_else(|_| "your-secret-key-change-in-production".to_string()),
            minio_endpoint: env::var("MINIO_ENDPOINT").ok(),
            minio_access_key: env::var("MINIO_ACCESS_KEY").ok(),
            minio_secret_key: env::var("MINIO_SECRET_KEY").ok(),
            minio_bucket: env::var("MINIO_BUCKET").ok(),
        })
    }
}
