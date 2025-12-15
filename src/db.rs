use sqlx::{PgPool, Postgres, Transaction};

pub async fn init(database_url: &str) -> anyhow::Result<PgPool> {
    // Try to parse DATABASE_URL first; fall back to direct connect
    let pool = if let Ok(url) = database_url.parse::<sqlx::postgres::PgConnectOptions>() {
        PgPool::connect_with(url).await?
    } else {
        PgPool::connect(database_url).await?
    };

    // Run migrations
    sqlx::migrate!("./migrations").run(&pool).await?;

    Ok(pool)
}

#[allow(dead_code)]
pub type DbPool = PgPool;
#[allow(dead_code)]
pub type DbTransaction<'a> = Transaction<'a, Postgres>;
