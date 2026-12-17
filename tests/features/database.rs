use sqlx::{AssertSqlSafe, Connection, Executor, PgConnection};

pub const VARIABLE: &str = "TEST_DATABASE_URL";
pub const TAG: &str = "database";
const PREFIX: &str = "stsvc_test_";

pub fn admin_url() -> Option<String> {
    std::env::var(VARIABLE)
        .ok()
        .filter(|value| !value.is_empty())
}

pub async fn create() -> Result<String, String> {
    let admin = admin_url().ok_or_else(|| format!("{VARIABLE} is not set"))?;
    let name = format!("{PREFIX}{}", uuid::Uuid::new_v4().simple());
    let mut connection = connect(&admin).await?;
    connection
        .execute(AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .await
        .map_err(|error| format!("cannot make the database {name}: {error}"))?;
    let _ = connection.close().await;
    Ok(with_database(&admin, &name))
}

pub async fn remove(url: &str) {
    let (Some(admin), Some(name)) = (admin_url(), database_name(url)) else {
        return;
    };
    if !name.starts_with(PREFIX)
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return;
    }
    if let Ok(mut connection) = connect(&admin).await {
        let _ = connection
            .execute(AssertSqlSafe(format!(
                "DROP DATABASE IF EXISTS {name} WITH (FORCE)"
            )))
            .await;
        let _ = connection.close().await;
    }
}

pub async fn connect(url: &str) -> Result<PgConnection, String> {
    PgConnection::connect(url)
        .await
        .map_err(|error| format!("cannot reach the test database: {error}"))
}

fn split(url: &str) -> Option<(&str, &str, &str)> {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let authority = base.find("://")? + 3;
    let path = base[authority..]
        .find('/')
        .map_or(base.len(), |index| index + authority);
    Some((&base[..path], base.get(path + 1..).unwrap_or(""), query))
}

fn with_database(url: &str, name: &str) -> String {
    match split(url) {
        Some((server, _, "")) => format!("{server}/{name}"),
        Some((server, _, query)) => format!("{server}/{name}?{query}"),
        None => url.to_string(),
    }
}

fn database_name(url: &str) -> Option<String> {
    split(url).map(|(_, name, _)| name.to_string())
}
