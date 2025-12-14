use sqlx::{PgPool, Postgres, Transaction};
use std::time::Duration;

pub async fn init(database_url: &str) -> anyhow::Result<PgPool> {
    // Try to parse DATABASE_URL first
    let pool = if let Ok(url) = database_url.parse::<sqlx::postgres::PgConnectOptions>() {
        PgPool::connect_with(url).await?
    } else {
        // Fallback to default connection
        PgPool::connect_with(
            sqlx::postgres::PgConnectOptions::new()
                .host("localhost")
                .port(5432)
                .database("kimai_backend")
                .username("postgres")
                .password("postgres")
                .application_name("kimai-backend")
        )
        .await
        .or_else(|_| {
            // Last resort: try direct connection
            PgPool::connect(database_url)
        })?
    };

    // Run migrations
    sqlx::migrate!("./migrations").run(&pool).await?;

    Ok(pool)
}

pub type DbPool = PgPool;
pub type DbTransaction<'a> = Transaction<'a, Postgres>;

