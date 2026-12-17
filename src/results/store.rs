use std::collections::HashMap;
use std::str::FromStr;
use std::time::Duration;

use sqlx::migrate::Migrator;
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use sqlx::{Connection, PgConnection};

use crate::config::Secret;

use super::Entry;

pub const TABLE: &str = "speed_test_results";
pub const WRITE_LIMIT: Duration = Duration::from_secs(3);
const START_LIMIT: Duration = Duration::from_secs(10);
const POOL_SIZE: u32 = 4;
const MISSING_TABLE: &str = "42P01";
const MIGRATE_LOCK: i64 = 7_311_532_046_177_001;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfinished {
    pub deleted: u64,
    pub error: String,
}

#[derive(Clone, Debug)]
pub struct Store {
    pool: PgPool,
}

impl Store {
    pub async fn open(url: &Secret) -> Result<Store, String> {
        let options = connect_options(url)?;
        within(START_LIMIT, check(&options)).await?;
        let pool = PgPoolOptions::new()
            .max_connections(POOL_SIZE)
            .min_connections(0)
            .acquire_timeout(WRITE_LIMIT)
            .idle_timeout(Duration::from_secs(60))
            .connect_lazy_with(options);
        Ok(Store { pool })
    }

    pub async fn insert(&self, entry: &Entry) -> Result<bool, String> {
        within(WRITE_LIMIT, async {
            let mut transaction = self.pool.begin().await.map_err(|error| error.to_string())?;
            let check = &entry.check;
            let inserted = sqlx::query(
                "INSERT INTO speed_test_results \
                 (test_id, brand, subscriber, ping_ms, download_mbps, upload_mbps, \
                 download_bytes, upload_bytes, ip, user_agent, server, started_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) \
                 ON CONFLICT (test_id) DO NOTHING",
            )
            .bind(check.test_id)
            .bind(check.brand.as_deref())
            .bind(check.subscriber.as_deref())
            .bind(entry.report.ping_ms)
            .bind(entry.report.download_mbps)
            .bind(entry.report.upload_mbps)
            .bind(check.download_bytes.map(to_bigint))
            .bind(check.upload_bytes.map(to_bigint))
            .bind(entry.ip)
            .bind(entry.user_agent.as_deref())
            .bind(entry.server.as_str())
            .bind(check.started_at)
            .execute(&mut *transaction)
            .await
            .map_err(|error| error.to_string())?
            .rows_affected();
            transaction
                .commit()
                .await
                .map_err(|error| error.to_string())?;
            Ok(inserted == 1)
        })
        .await
    }

    pub async fn delete_older_than(
        &self,
        days: u64,
        batch_size: u32,
        limit: Duration,
    ) -> Result<u64, Unfinished> {
        let deadline = tokio::time::Instant::now() + limit;
        let mut deleted = 0;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            match within(left, self.delete_batch(days, batch_size)).await {
                Ok(count) => {
                    deleted += count;
                    if count < u64::from(batch_size) {
                        return Ok(deleted);
                    }
                }
                Err(error) => return Err(Unfinished { deleted, error }),
            }
        }
    }

    async fn delete_batch(&self, days: u64, batch_size: u32) -> Result<u64, String> {
        let mut transaction = self.pool.begin().await.map_err(|error| error.to_string())?;
        let deleted = sqlx::query(
            "DELETE FROM speed_test_results WHERE id IN (SELECT id FROM speed_test_results \
             WHERE created_at < now() - make_interval(days => $1) ORDER BY id LIMIT $2)",
        )
        .bind(i32::try_from(days).unwrap_or(i32::MAX))
        .bind(i64::from(batch_size))
        .execute(&mut *transaction)
        .await
        .map_err(|error| error.to_string())?
        .rows_affected();
        transaction
            .commit()
            .await
            .map_err(|error| error.to_string())?;
        Ok(deleted)
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}

pub async fn migrate(url: &Secret) -> Result<i64, String> {
    let options = connect_options(url)?;
    within(START_LIMIT, apply(options)).await
}

async fn apply(options: PgConnectOptions) -> Result<i64, String> {
    let mut migrator = migrator();
    migrator.set_locking(false);
    migrator.set_ignore_missing(true);
    let mut connection = PgConnection::connect_with(&options)
        .await
        .map_err(|error| format!("the database cannot be reached: {error}"))?;
    let mut transaction = connection
        .begin()
        .await
        .map_err(|error| format!("the database cannot be reached: {error}"))?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(MIGRATE_LOCK)
        .execute(&mut *transaction)
        .await
        .map_err(|error| format!("the migration failed: {error}"))?;
    migrator
        .run(&mut *transaction)
        .await
        .map_err(|error| format!("the migration failed: {error}"))?;
    transaction
        .commit()
        .await
        .map_err(|error| format!("the migration failed: {error}"))?;
    let _ = connection.close().await;
    Ok(newest_version())
}

pub fn newest_version() -> i64 {
    migrator()
        .iter()
        .map(|migration| migration.version)
        .max()
        .unwrap_or_default()
}

fn migrator() -> Migrator {
    sqlx::migrate!()
}

pub fn connect_options(url: &Secret) -> Result<PgConnectOptions, String> {
    PgConnectOptions::from_str(url.expose())
        .map(|options| {
            options
                .statement_cache_capacity(0)
                .extra_float_digits(None)
                .application_name("speed_test_service")
        })
        .map_err(|_| "DATABASE_URL is not a PostgreSQL address that can be used".to_string())
}

async fn check(options: &PgConnectOptions) -> Result<(), String> {
    let mut connection = PgConnection::connect_with(options)
        .await
        .map_err(|error| format!("the database cannot be reached: {error}"))?;
    let mut transaction = connection
        .begin()
        .await
        .map_err(|error| format!("the database cannot be reached: {error}"))?;
    let applied: Vec<(i64, Vec<u8>)> =
        sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations WHERE success")
            .fetch_all(&mut *transaction)
            .await
            .map_err(|error| {
                if missing_table(&error) {
                    format!("the table {TABLE} is not made: run migrate")
                } else {
                    format!("the database cannot be read: {error}")
                }
            })?;
    let applied: HashMap<i64, Vec<u8>> = applied.into_iter().collect();
    let current = migrator().iter().all(|migration| {
        applied
            .get(&migration.version)
            .is_some_and(|checksum| *checksum == *migration.checksum)
    });
    if !current {
        return Err(format!(
            "the table {TABLE} is not at the newest version {}: run migrate",
            newest_version()
        ));
    }
    sqlx::query("SELECT 1 FROM speed_test_results LIMIT 1")
        .fetch_optional(&mut *transaction)
        .await
        .map_err(|error| {
            if missing_table(&error) {
                format!("the table {TABLE} is missing though the migrations say it was made")
            } else {
                format!("the database cannot be read: {error}")
            }
        })?;
    let _ = transaction.rollback().await;
    let _ = connection.close().await;
    Ok(())
}

fn missing_table(error: &sqlx::Error) -> bool {
    matches!(error, sqlx::Error::Database(database) if database.code().as_deref() == Some(MISSING_TABLE))
}

async fn within<T>(
    limit: Duration,
    work: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    tokio::time::timeout(limit, work)
        .await
        .unwrap_or_else(|_| Err(format!("gave up after {} seconds", limit.as_secs())))
}

fn to_bigint(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_migration_is_one_file() {
        assert_eq!(migrator().iter().count(), 1);
        assert_eq!(newest_version(), 1);
    }

    #[test]
    fn a_bad_address_is_refused_without_showing_it() {
        let error =
            connect_options(&Secret::new("postgres://app:hunter2@db:notaport/speed")).unwrap_err();
        assert!(!error.contains("hunter2"), "{error}");
        assert!(!error.contains("db:"), "{error}");
    }

    #[test]
    fn the_connections_name_the_service() {
        let options = connect_options(&Secret::new("postgres://app@db/speed")).unwrap();
        assert_eq!(options.get_application_name(), Some("speed_test_service"));
    }

    #[test]
    fn byte_counts_above_the_bigint_range_are_capped() {
        assert_eq!(to_bigint(5), 5);
        assert_eq!(to_bigint(u64::MAX), i64::MAX);
    }
}
