use std::pin::Pin;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};

use axum::body::Body;
use axum::extract::{MatchedPath, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use bytes::Bytes;
use http_body::{Frame, SizeHint};
use serde_json::Value;
use tokio::time::Instant;
use uuid::Uuid;

use crate::log::Log;
use crate::metrics::{self, Metrics};

pub const MAX_PATH_BYTES: usize = 256;

#[derive(Clone, Debug)]
pub struct Call(Arc<Record>);

#[derive(Clone, Debug)]
pub struct Recorder {
    pub log: Log,
    pub metrics: Metrics,
}

#[derive(Debug)]
struct Record {
    log: Log,
    metrics: Metrics,
    method: String,
    path: String,
    route: String,
    started: Instant,
    status: AtomicU16,
    bytes: AtomicU64,
    test_id: OnceLock<Uuid>,
}

impl Call {
    pub fn start(recorder: &Recorder, method: &str, path: &str, route: Option<&str>) -> Call {
        Call(Arc::new(Record {
            log: recorder.log.clone(),
            metrics: recorder.metrics.clone(),
            method: method.to_string(),
            path: short_path(path).to_string(),
            route: route.unwrap_or(metrics::OTHER_PATH).to_string(),
            started: Instant::now(),
            status: AtomicU16::new(0),
            bytes: AtomicU64::new(0),
            test_id: OnceLock::new(),
        }))
    }

    pub fn count(&self, bytes: u64) {
        self.0.bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    pub fn test_id(&self, test_id: Uuid) {
        let _ = self.0.test_id.set(test_id);
    }

    pub fn answered(&self, status: StatusCode) {
        self.0.status.store(status.as_u16(), Ordering::Relaxed);
    }
}

pub fn short_path(path: &str) -> &str {
    &path[..path.floor_char_boundary(MAX_PATH_BYTES)]
}

impl Drop for Record {
    fn drop(&mut self) {
        let status = match self.status.load(Ordering::Relaxed) {
            0 => StatusCode::BAD_REQUEST.as_u16(),
            status => status,
        };
        let duration_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut fields = vec![
            ("method", Value::from(self.method.as_str())),
            ("path", Value::from(self.path.as_str())),
            ("status", Value::from(status)),
            ("duration_ms", Value::from(duration_ms)),
            ("bytes", Value::from(self.bytes.load(Ordering::Relaxed))),
        ];
        if let Some(test_id) = self.test_id.get() {
            fields.push(("test_id", Value::from(test_id.to_string())));
        }
        self.log.info("call", &fields);
        self.metrics.call(&self.route, status);
    }
}

pub async fn record(
    State(recorder): State<Recorder>,
    mut request: Request,
    next: Next,
) -> Response {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let call = Call::start(
        &recorder,
        request.method().as_str(),
        request.uri().path(),
        route,
    );
    request.extensions_mut().insert(call.clone());
    let response = next.run(request).await;
    call.answered(response.status());
    response.map(|body| Body::new(Held { body, _call: call }))
}

struct Held {
    body: Body,
    _call: Call,
}

impl http_body::Body for Held {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        Pin::new(&mut self.get_mut().body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::Mutex;
    use std::time::Duration;

    use axum::Router;
    use axum::extract::Extension;
    use axum::routing::{get, post};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Buffer {
        fn lines(&self) -> Vec<Value> {
            String::from_utf8(self.0.lock().unwrap().clone())
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }
    }

    fn recorder(buffer: &Buffer) -> Recorder {
        Recorder {
            log: Log::new(buffer.clone()),
            metrics: Metrics::new(),
        }
    }

    fn router(recorder: Recorder) -> Router {
        Router::new()
            .route(
                "/ten",
                get(|Extension(call): Extension<Call>| async move {
                    call.count(10);
                    "0123456789"
                }),
            )
            .route("/plain", get(|| async { "no test bytes" }))
            .route(
                "/wait",
                post(|| async {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    "late"
                }),
            )
            .route_layer(axum::middleware::from_fn_with_state(recorder, record))
    }

    #[tokio::test]
    async fn the_line_is_written_when_the_body_has_gone() {
        let buffer = Buffer::default();
        let response = router(recorder(&buffer))
            .oneshot(Request::get("/ten?x=1").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert!(buffer.lines().is_empty());

        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body.len(), 10);

        let lines = buffer.lines();
        assert_eq!(lines.len(), 1);
        let line = &lines[0];
        assert_eq!(line["msg"], "call");
        assert_eq!(line["method"], "GET");
        assert_eq!(line["path"], "/ten");
        assert_eq!(line["status"], 200);
        assert_eq!(line["bytes"], 10);
        assert!(line["duration_ms"].is_u64());
    }

    #[tokio::test]
    async fn a_call_that_counts_nothing_says_0_bytes() {
        let buffer = Buffer::default();
        let response = router(recorder(&buffer))
            .oneshot(Request::get("/plain").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body.len(), 13);
        let lines = buffer.lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["bytes"], 0);
        assert_eq!(lines[0]["status"], 200);
    }

    #[test]
    fn a_long_path_is_cut_at_256_bytes_on_a_character_boundary() {
        let ascii = format!("/{}", "a".repeat(1000));
        assert_eq!(short_path(&ascii).len(), 256);
        let wide = format!("/{}", "\u{e9}".repeat(300));
        let cut = short_path(&wide);
        assert_eq!(cut.len(), 255);
        assert!(wide.starts_with(cut));
        assert_eq!(short_path("/health"), "/health");
    }

    #[tokio::test]
    async fn a_call_dropped_before_its_answer_is_written_as_400() {
        let buffer = Buffer::default();
        let call =
            router(recorder(&buffer)).oneshot(Request::post("/wait").body(Body::empty()).unwrap());
        assert!(
            tokio::time::timeout(Duration::from_millis(50), call)
                .await
                .is_err()
        );
        let lines = buffer.lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["status"], 400);
        assert_eq!(lines[0]["method"], "POST");
    }

    #[tokio::test]
    async fn a_call_is_counted_under_its_route_with_the_status_of_its_line() {
        let buffer = Buffer::default();
        let recorder = recorder(&buffer);
        let metrics = recorder.metrics.clone();
        let router = Router::new()
            .route("/item/{name}", get(|| async { StatusCode::NOT_FOUND }))
            .route_layer(axum::middleware::from_fn_with_state(recorder, record));
        for path in ["/item/a", "/item/b%20c", "/elsewhere"] {
            let response = router
                .clone()
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            response.into_body().collect().await.unwrap();
        }
        let text = metrics.text().unwrap();
        assert!(
            text.contains("speed_test_calls_total{path=\"/item/{name}\",status=\"404\"} 2\n"),
            "{text}"
        );
        assert!(!text.contains("elsewhere"), "{text}");
        assert!(!text.contains("b%20c"), "{text}");
        assert_eq!(buffer.lines().len(), 2);
    }

    #[tokio::test]
    async fn a_call_of_a_check_names_its_test_id() {
        let buffer = Buffer::default();
        let recorder = recorder(&buffer);
        let test_id = Uuid::from_u128(7);
        let call = Call::start(&recorder, "GET", "/api/info", Some("/api/info"));
        call.test_id(test_id);
        call.answered(StatusCode::OK);
        drop(call);
        drop(Call::start(
            &recorder,
            "GET",
            "/api/info",
            Some("/api/info"),
        ));
        let lines = buffer.lines();
        assert_eq!(lines[0]["test_id"], test_id.to_string());
        assert!(!lines[1].as_object().unwrap().contains_key("test_id"));
    }

    #[tokio::test]
    async fn a_call_without_a_route_is_counted_as_other() {
        let buffer = Buffer::default();
        let recorder = recorder(&buffer);
        drop(Call::start(&recorder, "GET", "/anything", None));
        let text = recorder.metrics.text().unwrap();
        assert!(
            text.contains("speed_test_calls_total{path=\"other\",status=\"400\"} 1\n"),
            "{text}"
        );
        assert_eq!(buffer.lines()[0]["path"], "/anything");
    }

    #[tokio::test]
    async fn an_unknown_path_writes_no_line() {
        let buffer = Buffer::default();
        let response = router(recorder(&buffer))
            .oneshot(Request::get("/other").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        drop(response);
        assert!(buffer.lines().is_empty());
    }
}
