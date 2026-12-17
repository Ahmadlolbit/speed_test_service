pub mod report;
pub mod retention;
pub mod store;

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Extension, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use http_body_util::{BodyExt, LengthLimitError, Limited};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::access::Caller;
use crate::answer;
use crate::app::Context;
use crate::checks::{Check, Unclaimed};
use crate::client_ip;
use crate::config::Config;
use crate::log::Log;
use crate::metrics::Metrics;
use crate::server::Peer;

use self::report::{MAX_BODY_BYTES, Report};
use self::store::Store;

const USER_AGENT_MAX_CHARS: usize = 255;
const BODY_TIME_LIMIT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckDetails {
    pub test_id: Option<Uuid>,
    pub brand: Option<String>,
    pub subscriber: Option<String>,
    pub download_bytes: Option<u64>,
    pub upload_bytes: Option<u64>,
    pub started_at: Option<OffsetDateTime>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub report: Report,
    pub check: CheckDetails,
    pub ip: IpAddr,
    pub user_agent: Option<String>,
    pub server: String,
}

#[derive(Clone, Debug)]
struct Results {
    config: Arc<Config>,
    log: Log,
    metrics: Metrics,
    store: Option<Store>,
}

pub fn routes(context: &Context) -> Router {
    Router::new()
        .route("/api/results", post(take))
        .with_state(Results {
            config: context.config.clone(),
            log: context.log.clone(),
            metrics: context.metrics.clone(),
            store: context.store.clone(),
        })
}

async fn take(
    State(results): State<Results>,
    Extension(Peer(peer)): Extension<Peer>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let body = match read_body(&parts.headers, body).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    let report = match Report::parse(&body) {
        Ok(report) => report,
        Err(message) => {
            return answer::error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_result", &message);
        }
    };
    let caller = parts.extensions.get::<Caller>();
    let check = parts.extensions.get::<Check>();
    let Some(store) = results.store.clone() else {
        if let Some(Err(unclaimed)) = check.map(Check::keep_result) {
            return unclaimed_answer(unclaimed);
        }
        let result = entry(&results, report, caller, check, &parts.headers, peer.ip());
        keep(&results, &result);
        return StatusCode::NO_CONTENT.into_response();
    };
    let claim = match check.map(Check::claim_result) {
        None => None,
        Some(Ok(claim)) => Some(claim),
        Some(Err(unclaimed)) => return unclaimed_answer(unclaimed),
    };
    let result = entry(&results, report, caller, check, &parts.headers, peer.ip());
    let writing = tokio::spawn(async move {
        let written = store.insert(&result).await;
        match &written {
            Ok(true) => keep(&results, &result),
            Ok(false) => {}
            Err(error) => {
                log_not_stored(&results.log, &result, error);
                results.metrics.result_not_stored();
            }
        }
        if let Some(claim) = claim {
            claim.finish(written.is_ok());
        }
        written.is_ok()
    });
    match writing.await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        _ => not_stored(),
    }
}

fn entry(
    results: &Results,
    report: Report,
    caller: Option<&Caller>,
    check: Option<&Check>,
    headers: &HeaderMap,
    peer: IpAddr,
) -> Entry {
    Entry {
        report,
        check: details(caller, check),
        ip: client_ip::find(peer, headers, &results.config.trusted_proxies),
        user_agent: user_agent(headers),
        server: results.config.server_id.clone(),
    }
}

fn unclaimed_answer(unclaimed: Unclaimed) -> Response {
    match unclaimed {
        Unclaimed::Kept => StatusCode::NO_CONTENT.into_response(),
        Unclaimed::BeingWritten => not_stored(),
    }
}

fn not_stored() -> Response {
    answer::error(
        StatusCode::SERVICE_UNAVAILABLE,
        "not_stored",
        "The result was not stored.",
    )
}

fn details(caller: Option<&Caller>, check: Option<&Check>) -> CheckDetails {
    let (Some(caller), Some(check)) = (caller, check) else {
        return CheckDetails::default();
    };
    let moved = check.moved();
    CheckDetails {
        test_id: Some(caller.jti),
        brand: Some(caller.iss.clone()),
        subscriber: caller.sub.clone(),
        download_bytes: Some(moved.download),
        upload_bytes: Some(moved.upload),
        started_at: Some(check.started_at()),
    }
}

async fn read_body(headers: &HeaderMap, body: Body) -> std::result::Result<Bytes, Response> {
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());
    if declared.is_some_and(|length| length > MAX_BODY_BYTES as u64) {
        return Err(closing(too_large()));
    }
    match tokio::time::timeout(
        BODY_TIME_LIMIT,
        Limited::new(body, MAX_BODY_BYTES).collect(),
    )
    .await
    {
        Ok(Ok(collected)) => Ok(collected.to_bytes()),
        Ok(Err(error)) if error.downcast_ref::<LengthLimitError>().is_some() => {
            Err(closing(too_large()))
        }
        Ok(Err(_)) => Err(closing(answer::error(
            StatusCode::BAD_REQUEST,
            "invalid_result",
            "The body could not be read.",
        ))),
        Err(_) => Err(closing(answer::error(
            StatusCode::REQUEST_TIMEOUT,
            "stalled",
            "The body did not arrive within 10 seconds.",
        ))),
    }
}

fn too_large() -> Response {
    answer::error(
        StatusCode::PAYLOAD_TOO_LARGE,
        "too_large",
        "The body is over 4 KiB.",
    )
}

fn closing(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
    response
}

fn keep(results: &Results, result: &Entry) {
    log_result(&results.log, result);
    results
        .metrics
        .result(result.check.brand.as_deref(), &result.report);
}

fn log_result(log: &Log, result: &Entry) {
    log.info("result", &result_fields(result));
}

fn log_not_stored(log: &Log, result: &Entry, error: &str) {
    let mut fields = result_fields(result);
    fields.push(("error", Value::from(error)));
    log.error("result not stored", &fields);
}

fn result_fields(result: &Entry) -> Vec<(&'static str, Value)> {
    let check = &result.check;
    vec![
        ("ping_ms", Value::from(result.report.ping_ms)),
        ("download_mbps", Value::from(result.report.download_mbps)),
        ("upload_mbps", Value::from(result.report.upload_mbps)),
        (
            "test_id",
            Value::from(check.test_id.map(|test_id| test_id.to_string())),
        ),
        ("brand", Value::from(check.brand.clone())),
        ("subscriber", Value::from(check.subscriber.clone())),
        ("download_bytes", Value::from(check.download_bytes)),
        ("upload_bytes", Value::from(check.upload_bytes)),
        ("ip", Value::from(result.ip.to_string())),
        ("server", Value::from(result.server.clone())),
    ]
}

fn user_agent(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::USER_AGENT)?;
    let text = String::from_utf8_lossy(value.as_bytes());
    Some(text.chars().take(USER_AGENT_MAX_CHARS).collect())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use axum::http::HeaderValue;

    use super::*;

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn report() -> Report {
        Report {
            ping_ms: 23.4,
            download_mbps: 48.21,
            upload_mbps: 11.07,
        }
    }

    #[tokio::test]
    async fn the_details_of_a_check_are_the_tokens_and_the_bytes_it_moved() {
        use crate::checks::{Checks, Limits};
        use crate::metrics::Direction;

        let caller = Caller {
            jti: Uuid::from_u128(9),
            iss: "brand-b".to_string(),
            sub: Some("000000000".to_string()),
            expires_at: std::time::SystemTime::now() + Duration::from_secs(300),
        };
        let wall = std::time::SystemTime::now();
        let check = Checks::new(Limits::default(), Duration::ZERO).enter(
            &caller,
            wall,
            tokio::time::Instant::now(),
        );
        let download = check.start(Direction::Download, Some(1000)).unwrap();
        assert!(download.moved(400));
        let upload = check.start(Direction::Upload, None).unwrap();
        assert!(upload.moved(70));
        assert_eq!(
            details(Some(&caller), Some(&check)),
            CheckDetails {
                test_id: Some(caller.jti),
                brand: Some("brand-b".to_string()),
                subscriber: Some("000000000".to_string()),
                download_bytes: Some(400),
                upload_bytes: Some(70),
                started_at: Some(OffsetDateTime::from(wall)),
            }
        );
        assert_eq!(details(None, None), CheckDetails::default());
    }

    #[test]
    fn the_user_agent_is_cut_at_255_characters() {
        let mut headers = HeaderMap::new();
        assert_eq!(user_agent(&headers), None);
        headers.insert(header::USER_AGENT, HeaderValue::from_static("App/1.0"));
        assert_eq!(user_agent(&headers).as_deref(), Some("App/1.0"));
        let long = "a".repeat(300);
        headers.insert(header::USER_AGENT, HeaderValue::from_str(&long).unwrap());
        assert_eq!(user_agent(&headers).map(|text| text.len()), Some(255));
        headers.insert(
            header::USER_AGENT,
            HeaderValue::from_bytes("é".repeat(200).as_bytes()).unwrap(),
        );
        assert_eq!(
            user_agent(&headers).map(|text| text.chars().count()),
            Some(200)
        );
    }

    #[test]
    fn the_log_line_writes_null_for_what_the_check_did_not_give() {
        let buffer = Buffer::default();
        let log = Log::new(buffer.clone());
        let result = Entry {
            report: report(),
            check: CheckDetails::default(),
            ip: "203.0.113.77".parse().unwrap(),
            user_agent: None,
            server: "server-a".to_string(),
        };
        log_result(&log, &result);
        let text = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
        let line: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(line["msg"], "result");
        assert_eq!(line["level"], "INFO");
        assert_eq!(line["ping_ms"], 23.4);
        assert_eq!(line["download_mbps"], 48.21);
        assert_eq!(line["upload_mbps"], 11.07);
        for key in [
            "test_id",
            "brand",
            "subscriber",
            "download_bytes",
            "upload_bytes",
        ] {
            assert_eq!(line[key], Value::Null, "{key}");
            assert!(line.as_object().unwrap().contains_key(key), "{key}");
        }
        assert_eq!(line["ip"], "203.0.113.77");
        assert_eq!(line["server"], "server-a");
    }

    #[test]
    fn the_log_line_carries_what_the_check_gave() {
        let buffer = Buffer::default();
        let log = Log::new(buffer.clone());
        let test_id = Uuid::new_v4();
        let result = Entry {
            report: report(),
            check: CheckDetails {
                test_id: Some(test_id),
                brand: Some("brand-a".to_string()),
                subscriber: Some("000000000".to_string()),
                download_bytes: Some(10_485_760),
                upload_bytes: Some(1_048_576),
                started_at: Some(OffsetDateTime::now_utc()),
            },
            ip: "2001:db8::7".parse().unwrap(),
            user_agent: None,
            server: "server-a".to_string(),
        };
        log_result(&log, &result);
        let text = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
        let line: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(line["test_id"], test_id.to_string());
        assert_eq!(line["brand"], "brand-a");
        assert_eq!(line["subscriber"], "000000000");
        assert_eq!(line["download_bytes"], 10_485_760);
        assert_eq!(line["upload_bytes"], 1_048_576);
        assert_eq!(line["ip"], "2001:db8::7");
    }

    #[test]
    fn the_not_stored_line_carries_every_field_of_the_result_and_the_error() {
        let buffer = Buffer::default();
        let log = Log::new(buffer.clone());
        let test_id = Uuid::new_v4();
        let result = Entry {
            report: report(),
            check: CheckDetails {
                test_id: Some(test_id),
                brand: Some("brand-b".to_string()),
                subscriber: Some("000000000".to_string()),
                download_bytes: Some(4096),
                upload_bytes: Some(2048),
                started_at: Some(OffsetDateTime::now_utc()),
            },
            ip: "198.51.100.9".parse().unwrap(),
            user_agent: None,
            server: "server-a".to_string(),
        };
        log_not_stored(&log, &result, "the write took over 3 seconds");
        let text = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
        let line: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(line["msg"], "result not stored");
        assert_eq!(line["level"], "ERROR");
        assert_eq!(line["error"], "the write took over 3 seconds");
        assert_eq!(result_fields(&result).len(), 10);
        for (key, value) in result_fields(&result) {
            assert_eq!(line[key], value, "{key}");
        }
        assert_eq!(line["test_id"], test_id.to_string());
        assert_eq!(line["download_bytes"], 4096);
        assert_eq!(line["ping_ms"], 23.4);
    }
}
