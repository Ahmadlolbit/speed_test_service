use std::net::TcpListener;
use std::time::{Duration, Instant};

use cucumber::gherkin::Step;
use cucumber::{given, then, when};
use serde_json::Value;
use speed_test_service::app;
use speed_test_service::config::Secret;
use speed_test_service::log::Log;
use speed_test_service::results::report::Report;
use speed_test_service::results::store::Store;
use speed_test_service::results::{CheckDetails, Entry};
use sqlx::{Connection, Executor};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::database;
use crate::world::{Outcome, Service};

const GOOD_RESULT: &str = r#"{"ping_ms":23.4,"download_mbps":48.21,"upload_mbps":11.07}"#;

#[given(regex = r"^the service has a database of its own$")]
async fn a_database_of_its_own(service: &mut Service) -> Outcome {
    let url = database::create().await?;
    service.set("DATABASE_URL", &url);
    Ok(())
}

#[given(regex = r"^the database is migrated$")]
async fn the_database_is_migrated(service: &mut Service) -> Outcome {
    let vars = service.settings.clone().into_iter().collect();
    match app::migrate(vars, Log::new(std::io::sink())).await {
        0 => Ok(()),
        code => Err(format!("migrate ended with code {code}")),
    }
}

#[given(regex = r#"^DATABASE_URL points at a closed port with the password "(.*)"$"#)]
fn database_url_points_at_a_closed_port(service: &mut Service, password: String) -> Outcome {
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map_err(|error| error.to_string())?
        .port();
    service.set(
        "DATABASE_URL",
        &format!("postgres://speed:{password}@127.0.0.1:{port}/speed"),
    );
    Ok(())
}

#[when(regex = r"^migrate runs$")]
async fn migrate_runs(service: &mut Service) {
    let vars = service.settings.clone().into_iter().collect();
    let code = app::migrate(vars, Log::new(service.log.clone())).await;
    service.exit_code = Some(code);
}

#[when(regex = r"^migrate runs against an address that never answers$")]
async fn migrate_runs_against_a_silent_address(service: &mut Service) -> Outcome {
    let silent = TcpListener::bind("127.0.0.1:0").map_err(|error| error.to_string())?;
    let port = silent
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    service.set(
        "DATABASE_URL",
        &format!("postgres://speed:made-up-secret@127.0.0.1:{port}/speed"),
    );
    let vars = service.settings.clone().into_iter().collect();
    let started = Instant::now();
    let code = app::migrate(vars, Log::new(service.log.clone())).await;
    service.stopped_in = Some(started.elapsed());
    service.exit_code = Some(code);
    drop(silent);
    Ok(())
}

#[then(regex = r"^it took from (\d+) to (\d+) seconds$")]
fn it_took(service: &mut Service, from: u64, to: u64) -> Outcome {
    match service.stopped_in {
        Some(took) if took >= Duration::from_secs(from) && took <= Duration::from_secs(to) => {
            Ok(())
        }
        took => Err(format!("it took {took:?}, want {from} to {to} seconds")),
    }
}

#[then(regex = r"^four migrate runs started at the same moment all end with exit code 0$")]
async fn four_migrate_runs(service: &mut Service) -> Outcome {
    let runs = (0..4).map(|_| {
        let vars = service.settings.clone().into_iter().collect();
        app::migrate(vars, Log::new(service.log.clone()))
    });
    let codes = futures_util::future::join_all(runs).await;
    if codes.iter().all(|code| *code == 0) {
        Ok(())
    } else {
        Err(format!(
            "the runs ended with {codes:?}: {}",
            service.log.text()
        ))
    }
}

#[given(regex = r"^the database holds (\d+) results older than (\d+) days$")]
async fn the_database_holds_old_results(service: &mut Service, count: i32, days: i32) -> Outcome {
    let mut connection = database::connect(scenario_url(service)?).await?;
    sqlx::query(
        "INSERT INTO speed_test_results (ping_ms, download_mbps, upload_mbps, ip, server, created_at) \
         SELECT 1, 2, 3, '203.0.113.77', 'server-a', now() - make_interval(days => $2) \
         FROM generate_series(1, $1)",
    )
    .bind(count)
    .bind(days)
    .execute(&mut connection)
    .await
    .map_err(|error| error.to_string())?;
    let _ = connection.close().await;
    Ok(())
}

#[given(regex = r"^the newest (\d+) rows are locked for (\d+) seconds$")]
async fn the_newest_rows_are_locked(service: &mut Service, count: i64, seconds: u64) -> Outcome {
    let url = scenario_url(service)?.to_string();
    let (locked, is_locked) = oneshot::channel::<Result<(), String>>();
    tokio::spawn(async move {
        let mut connection = match database::connect(&url).await {
            Ok(connection) => connection,
            Err(error) => {
                let _ = locked.send(Err(error));
                return;
            }
        };
        let taken = async {
            connection.execute("BEGIN").await?;
            sqlx::query("SELECT id FROM speed_test_results ORDER BY id DESC LIMIT $1 FOR UPDATE")
                .bind(count)
                .fetch_all(&mut connection)
                .await
        }
        .await;
        if let Err(error) = taken {
            let _ = locked.send(Err(error.to_string()));
            return;
        }
        let _ = locked.send(Ok(()));
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        let _ = connection.execute("ROLLBACK").await;
    });
    is_locked
        .await
        .map_err(|_| "the lock was never taken".to_string())?
}

#[then(
    regex = r"^deleting results older than (\d+) days in batches of (\d+) within (\d+) seconds stops after deleting (\d+)$"
)]
async fn deleting_stops_after(
    service: &mut Service,
    days: u64,
    batch_size: u32,
    seconds: u64,
    want: u64,
) -> Outcome {
    let store = Store::open(&Secret::new(scenario_url(service)?)).await?;
    let outcome = store
        .delete_older_than(days, batch_size, Duration::from_secs(seconds))
        .await;
    store.close().await;
    match outcome {
        Err(unfinished) if unfinished.deleted == want => Ok(()),
        other => Err(format!(
            "the run ended with {other:?}, want it stopped after {want}"
        )),
    }
}

#[then(regex = r"^the service still starts$")]
async fn the_service_still_starts(service: &mut Service) -> Outcome {
    service.runs().await
}

#[given(regex = r"^the database runs (.+)$")]
async fn the_database_runs(service: &mut Service, statement: String) -> Outcome {
    let mut connection = database::connect(scenario_url(service)?).await?;
    connection
        .execute(sqlx::AssertSqlSafe(statement.clone()))
        .await
        .map_err(|error| format!("{statement} failed: {error}"))?;
    let _ = connection.close().await;
    Ok(())
}

#[given(regex = r"^the table speed_test_results is locked for (\d+) seconds$")]
async fn the_table_is_locked(service: &mut Service, seconds: u64) -> Outcome {
    let url = scenario_url(service)?.to_string();
    let (locked, is_locked) = oneshot::channel::<Result<(), String>>();
    tokio::spawn(async move {
        let mut connection = match database::connect(&url).await {
            Ok(connection) => connection,
            Err(error) => {
                let _ = locked.send(Err(error));
                return;
            }
        };
        let Ok(mut transaction) = connection.begin().await else {
            let _ = locked.send(Err("cannot begin".to_string()));
            return;
        };
        if let Err(error) = transaction
            .execute("LOCK TABLE speed_test_results IN ACCESS EXCLUSIVE MODE")
            .await
        {
            let _ = locked.send(Err(error.to_string()));
            return;
        }
        let _ = locked.send(Ok(()));
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        let _ = transaction.rollback().await;
    });
    is_locked
        .await
        .map_err(|_| "the lock was never taken".to_string())?
}

#[when(regex = r"^a good result arrives$")]
async fn a_good_result_arrives(service: &mut Service) -> Outcome {
    service
        .send(
            "POST",
            "/api/results",
            &[("User-Agent".to_string(), "SpeedTestApp/2.1".to_string())],
            GOOD_RESULT.as_bytes().to_vec(),
        )
        .await
}

#[when(regex = r"^a good result arrives and is answered after (\d+) to (\d+) seconds$")]
async fn a_good_result_is_answered_after(service: &mut Service, from: u64, to: u64) -> Outcome {
    let started = Instant::now();
    a_good_result_arrives(service).await?;
    let took = started.elapsed();
    if took >= Duration::from_secs(from) && took <= Duration::from_secs(to) {
        Ok(())
    } else {
        Err(format!(
            "the answer took {took:?}, want {from} to {to} seconds"
        ))
    }
}

#[when(regex = r#"^two results with the test id "(.*)" are stored$"#)]
async fn two_results_with_one_test_id(service: &mut Service, test_id: String) -> Outcome {
    let test_id = Uuid::parse_str(&test_id).map_err(|error| error.to_string())?;
    let store = Store::open(&Secret::new(scenario_url(service)?)).await?;
    let entry = Entry {
        report: Report {
            ping_ms: 10.0,
            download_mbps: 20.0,
            upload_mbps: 30.0,
        },
        check: CheckDetails {
            test_id: Some(test_id),
            brand: Some("brand-a".to_string()),
            subscriber: Some("000000000".to_string()),
            download_bytes: Some(10_485_760),
            upload_bytes: Some(1_048_576),
            started_at: Some(time::OffsetDateTime::now_utc()),
        },
        ip: "203.0.113.77"
            .parse()
            .map_err(|_| "bad address".to_string())?,
        user_agent: None,
        server: "server-a".to_string(),
    };
    let first = store.insert(&entry).await?;
    let mut second_entry = entry.clone();
    second_entry.report.ping_ms = 99.0;
    let second = store.insert(&second_entry).await?;
    store.close().await;
    match (first, second) {
        (true, false) => Ok(()),
        got => Err(format!("stored {got:?}, want the first only")),
    }
}

#[then(regex = r"^the table speed_test_results holds (\d+) rows?$")]
async fn the_table_holds(service: &mut Service, want: i64) -> Outcome {
    let got = count_rows(service).await?;
    if got == want {
        Ok(())
    } else {
        Err(format!("the table holds {got} rows, want {want}"))
    }
}

#[then(regex = r"^after (\d+) seconds the table speed_test_results holds (\d+) rows?$")]
async fn after_seconds_the_table_holds(service: &mut Service, seconds: u64, want: i64) -> Outcome {
    tokio::time::sleep(Duration::from_secs(seconds)).await;
    the_table_holds(service, want).await
}

#[then(regex = r"^the stored row has:$")]
async fn the_stored_row_has(service: &mut Service, #[step] step: &Step) -> Outcome {
    let mut connection = database::connect(scenario_url(service)?).await?;
    let rows: Vec<(String,)> =
        sqlx::query_as("SELECT row_to_json(stored)::text FROM speed_test_results AS stored")
            .fetch_all(&mut connection)
            .await
            .map_err(|error| error.to_string())?;
    let _ = connection.close().await;
    let [(row,)] = rows.as_slice() else {
        return Err(format!("the table holds {} rows, want 1", rows.len()));
    };
    let row: Value = serde_json::from_str(row).map_err(|error| error.to_string())?;
    let table = step
        .table
        .as_ref()
        .ok_or_else(|| "the step has no table".to_string())?;
    for cells in table.rows.iter().skip(1) {
        let got = &row[cells[0].as_str()];
        let matches = match cells[1].as_str() {
            "set" => !got.is_null(),
            want => {
                let want: Value = serde_json::from_str(want)
                    .map_err(|error| format!("{want} is not JSON: {error}"))?;
                *got == want
            }
        };
        if !matches {
            return Err(format!("{} is {got}, want {}: {row}", cells[0], cells[1]));
        }
    }
    Ok(())
}

#[given(regex = r"^the table already holds a row with the test id of the token$")]
async fn a_row_with_the_test_id_is_there(service: &mut Service) -> Outcome {
    let test_id = crate::steps::checks::test_id(service)?;
    let mut connection = database::connect(scenario_url(service)?).await?;
    sqlx::query(
        "INSERT INTO speed_test_results (test_id, ping_ms, download_mbps, upload_mbps, ip, server) \
         VALUES ($1::uuid, 1, 1, 1, '127.0.0.1', 'server-a')",
    )
    .bind(test_id)
    .execute(&mut connection)
    .await
    .map_err(|error| error.to_string())?;
    let _ = connection.close().await;
    Ok(())
}

#[then(regex = r"^the stored row has the test id of the token$")]
async fn the_stored_row_has_the_test_id(service: &mut Service) -> Outcome {
    let want = crate::steps::checks::test_id(service)?;
    let mut connection = database::connect(scenario_url(service)?).await?;
    let rows: Vec<(String,)> = sqlx::query_as("SELECT test_id::text FROM speed_test_results")
        .fetch_all(&mut connection)
        .await
        .map_err(|error| error.to_string())?;
    let _ = connection.close().await;
    match rows.as_slice() {
        [(got,)] if *got == want => Ok(()),
        got => Err(format!("the table holds {got:?}, want one row with {want}")),
    }
}

#[then(regex = r"^the log does not show the database address or its password$")]
fn the_log_does_not_show_the_database(service: &mut Service) -> Outcome {
    let url = service
        .settings
        .get("DATABASE_URL")
        .ok_or_else(|| "DATABASE_URL is not set".to_string())?;
    let after_scheme = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
    let (credentials, address) = after_scheme.split_once('@').unwrap_or(("", after_scheme));
    let password = credentials
        .split_once(':')
        .map_or("", |(_, password)| password);
    let host = address.split('/').next().unwrap_or(address);
    let log = service.log.text();
    for secret in [url.as_str(), password, host] {
        if !secret.is_empty() && log.contains(secret) {
            return Err(format!("the log shows {secret:?}: {log}"));
        }
    }
    Ok(())
}

async fn count_rows(service: &Service) -> Result<i64, String> {
    let mut connection = database::connect(scenario_url(service)?).await?;
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM speed_test_results")
        .fetch_one(&mut connection)
        .await
        .map_err(|error| error.to_string())?;
    let _ = connection.close().await;
    Ok(count)
}

fn scenario_url(service: &Service) -> Result<&str, String> {
    service
        .settings
        .get("DATABASE_URL")
        .map(String::as_str)
        .ok_or_else(|| "the scenario has no database".to_string())
}

#[then(
    regex = r#"^the log gets a line "(.*)" at level (DEBUG|INFO|WARN|ERROR) within (\d+) seconds$"#
)]
async fn the_log_gets_a_line(
    service: &mut Service,
    msg: String,
    level: String,
    seconds: u64,
) -> Outcome {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        let found = service
            .log
            .lines()
            .iter()
            .any(|line| line["msg"] == msg.as_str() && line["level"] == level.as_str());
        if found {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!(
                "the log got no line {msg:?} at level {level}: {}",
                service.log.text()
            ));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
