use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::task::{Context, Poll};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use bytes::Bytes;
use http_body::{Frame, SizeHint};
use serde_json::Value;
use tokio::time::Instant;

use crate::log::Log;

pub const MAX_PATH_BYTES: usize = 256;

#[derive(Clone, Debug)]
pub struct Call(Arc<Record>);

#[derive(Debug)]
struct Record {
    log: Log,
    method: String,
    path: String,
    started: Instant,
    status: AtomicU16,
    bytes: AtomicU64,
}

impl Call {
    pub fn start(log: Log, method: &str, path: &str) -> Call {
        Call(Arc::new(Record {
            log,
            method: method.to_string(),
            path: short_path(path).to_string(),
            started: Instant::now(),
            status: AtomicU16::new(0),
            bytes: AtomicU64::new(0),
        }))
    }

    pub fn count(&self, bytes: u64) {
        self.0.bytes.fetch_add(bytes, Ordering::Relaxed);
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
        self.log.info(
            "call",
            &[
                ("method", Value::from(self.method.as_str())),
                ("path", Value::from(self.path.as_str())),
                ("status", Value::from(status)),
                ("duration_ms", Value::from(duration_ms)),
                ("bytes", Value::from(self.bytes.load(Ordering::Relaxed))),
            ],
        );
    }
}

pub async fn record(State(log): State<Log>, mut request: Request, next: Next) -> Response {
    let call = Call::start(log, request.method().as_str(), request.uri().path());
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

    fn router(log: Log) -> Router {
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
            .route_layer(axum::middleware::from_fn_with_state(log, record))
    }

    #[tokio::test]
    async fn the_line_is_written_when_the_body_has_gone() {
        let buffer = Buffer::default();
        let response = router(Log::new(buffer.clone()))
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
        let response = router(Log::new(buffer.clone()))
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
        let call = router(Log::new(buffer.clone()))
            .oneshot(Request::post("/wait").body(Body::empty()).unwrap());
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
    async fn an_unknown_path_writes_no_line() {
        let buffer = Buffer::default();
        let response = router(Log::new(buffer.clone()))
            .oneshot(Request::get("/other").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        drop(response);
        assert!(buffer.lines().is_empty());
    }
}
