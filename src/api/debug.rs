use crate::auth::Claims;
use axum::{extract::Extension, http::StatusCode, response::Json, routing::get, Router};
use serde::Serialize;

#[derive(Serialize)]
struct Whoami {
    user_id: String,
    mix_id: String,
    token_version: i32,
    exp: usize,
}

pub fn routes() -> Router {
    Router::new().route("/debug/whoami", get(whoami))
}

async fn whoami(Extension(claims): Extension<Claims>) -> Result<Json<Whoami>, StatusCode> {
    Ok(Json(Whoami {
        user_id: claims.user_id.clone(),
        mix_id: claims.mix_id.clone(),
        token_version: claims.token_version,
        exp: claims.exp,
    }))
}
