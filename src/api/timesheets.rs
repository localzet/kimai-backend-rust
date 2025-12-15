use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::Json,
    routing::{get, post},
    Extension, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::Claims;
use crate::models::{CreateTimesheet, Timesheet};

// Helper to extract Claims from request
#[async_trait]
impl<S> FromRequestParts<S> for Claims
where
    S: Send + Sync,
{
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Claims>()
            .cloned()
            .ok_or(StatusCode::UNAUTHORIZED)
    }
}
use chrono::Utc;

#[derive(Debug, Deserialize)]
pub struct TimesheetQuery {
    pub start_date: Option<DateTime<Utc>>,
    pub end_date: Option<DateTime<Utc>>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct TimesheetListResponse {
    pub timesheets: Vec<Timesheet>,
    pub total: i64,
}

pub fn routes(pool: PgPool) -> Router {
    Router::new()
        .route(
            "/api/timesheets",
            get(list_timesheets).post(create_timesheet),
        )
        .route("/api/timesheets/:id", get(get_timesheet))
        .with_state(pool)
}

async fn list_timesheets(
    State(pool): State<PgPool>,
    Extension(claims): Extension<Claims>,
    Query(query): Query<TimesheetQuery>,
) -> Result<Json<TimesheetListResponse>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id).map_err(|_| StatusCode::BAD_REQUEST)?;

    let limit = query.limit.unwrap_or(100).min(1000);
    let offset = query.offset.unwrap_or(0);

    let mut sql = "SELECT * FROM timesheets WHERE user_id = $1".to_string();
    let mut params: Vec<String> = vec![user_id.to_string()];

    if let Some(start_date) = query.start_date {
        sql.push_str(" AND begin >= $2");
        params.push(start_date.to_rfc3339());
    }

    if let Some(end_date) = query.end_date {
        let param_idx = params.len() + 1;
        sql.push_str(&format!(" AND begin <= ${}", param_idx));
        params.push(end_date.to_rfc3339());
    }

    sql.push_str(" ORDER BY begin DESC LIMIT $");
    let limit_param = params.len() + 1;
    sql.push_str(&limit_param.to_string());
    sql.push_str(" OFFSET $");
    let offset_param = params.len() + 2;
    sql.push_str(&offset_param.to_string());

    // Simplified query - in production, use proper parameterized queries
    let timesheets = sqlx::query_as::<_, Timesheet>(
        "SELECT * FROM timesheets WHERE user_id = $1 ORDER BY begin DESC LIMIT $2 OFFSET $3",
    )
    .bind(user_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let total = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM timesheets WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(TimesheetListResponse { timesheets, total }))
}

async fn get_timesheet(
    State(pool): State<PgPool>,
    Extension(claims): Extension<Claims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Timesheet>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id).map_err(|_| StatusCode::BAD_REQUEST)?;

    let timesheet =
        sqlx::query_as::<_, Timesheet>("SELECT * FROM timesheets WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user_id)
            .fetch_optional(&pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .ok_or(StatusCode::NOT_FOUND)?;

    Ok(Json(timesheet))
}

async fn create_timesheet(
    State(pool): State<PgPool>,
    Extension(claims): Extension<Claims>,
    Json(data): Json<CreateTimesheet>,
) -> Result<Json<Timesheet>, StatusCode> {
    let user_id = Uuid::parse_str(&claims.user_id).map_err(|_| StatusCode::BAD_REQUEST)?;

    let id = Uuid::new_v4();
    let now = Utc::now();

    let timesheet = sqlx::query_as::<_, Timesheet>(
        r#"
        INSERT INTO timesheets (
            id, user_id, kimai_id, begin, "end", duration,
            project_id, project_name, activity_id, activity_name,
            description, tags, meta_fields, created_at, updated_at
        ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
        RETURNING *
        "#,
    )
    .bind(id)
    .bind(user_id)
    .bind(data.kimai_id)
    .bind(data.begin)
    .bind(data.end)
    .bind(data.duration)
    .bind(data.project_id)
    .bind(data.project_name)
    .bind(data.activity_id)
    .bind(data.activity_name)
    .bind(data.description)
    .bind(&data.tags)
    .bind(data.meta_fields)
    .bind(now)
    .bind(now)
    .fetch_one(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(timesheet))
}
