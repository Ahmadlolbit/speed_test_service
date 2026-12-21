use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use prometheus_client::encoding::{EncodeLabelSet, prometheus_text};
use prometheus_client::metrics::counter::Counter;
use prometheus_client::metrics::family::Family;
use prometheus_client::metrics::gauge::Gauge;
use prometheus_client::metrics::histogram::Histogram;
use prometheus_client::registry::Registry;

use crate::answer;
use crate::results::report::Report;

pub const OTHER_PATH: &str = "other";
pub const NO_BRAND: &str = "none";
const PING_BUCKETS: [f64; 8] = [5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0];
const SPEED_BUCKETS: [f64; 10] = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0];

#[derive(Clone)]
pub struct Metrics(Arc<Inner>);

struct Inner {
    registry: Registry,
    calls: Family<CallLabels, Counter>,
    unauthorized: Family<ReasonLabels, Counter>,
    bytes: Family<DirectionLabels, Counter>,
    transfers: Gauge,
    results: Family<BrandLabels, Counter>,
    results_not_stored: Counter,
    ping: Histogram,
    download: Histogram,
    upload: Histogram,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Download,
    Upload,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct CallLabels {
    path: String,
    status: u16,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct ReasonLabels {
    reason: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct DirectionLabels {
    direction: &'static str,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct BrandLabels {
    brand: String,
}

#[derive(Debug)]
pub struct Running(Metrics);

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Download => "download",
            Direction::Upload => "upload",
        }
    }
}

impl Metrics {
    pub fn new() -> Metrics {
        let mut registry = Registry::default();
        let calls = Family::<CallLabels, Counter>::default();
        let unauthorized = Family::<ReasonLabels, Counter>::default();
        let bytes = Family::<DirectionLabels, Counter>::default();
        let transfers = Gauge::default();
        let results = Family::<BrandLabels, Counter>::default();
        let results_not_stored = Counter::default();
        let ping = Histogram::new(PING_BUCKETS);
        let download = Histogram::new(SPEED_BUCKETS);
        let upload = Histogram::new(SPEED_BUCKETS);
        registry.register(
            "speed_test_calls",
            "Calls answered, by route and status",
            calls.clone(),
        );
        registry.register(
            "speed_test_bytes",
            "Test bytes moved, by direction",
            bytes.clone(),
        );
        registry.register(
            "speed_test_transfers",
            "Transfers that hold a place now",
            transfers.clone(),
        );
        registry.register(
            "speed_test_unauthorized",
            "Calls refused for their access, by reason",
            unauthorized.clone(),
        );
        registry.register(
            "speed_test_results",
            "Results taken, by brand",
            results.clone(),
        );
        registry.register(
            "speed_test_results_not_stored",
            "Results the database did not take",
            results_not_stored.clone(),
        );
        registry.register(
            "speed_test_result_ping_ms",
            "Ping of the results taken, in milliseconds",
            ping.clone(),
        );
        registry.register(
            "speed_test_result_download_mbps",
            "Download speed of the results taken, in megabits a second",
            download.clone(),
        );
        registry.register(
            "speed_test_result_upload_mbps",
            "Upload speed of the results taken, in megabits a second",
            upload.clone(),
        );
        Metrics(Arc::new(Inner {
            registry,
            calls,
            unauthorized,
            bytes,
            transfers,
            results,
            results_not_stored,
            ping,
            download,
            upload,
        }))
    }

    pub fn call(&self, path: &str, status: u16) {
        self.0
            .calls
            .get_or_create(&CallLabels {
                path: path.to_string(),
                status,
            })
            .inc();
    }

    pub fn unauthorized(&self, reason: &'static str) {
        self.0
            .unauthorized
            .get_or_create(&ReasonLabels { reason })
            .inc();
    }

    pub fn moved(&self, direction: Direction, bytes: u64) {
        self.0
            .bytes
            .get_or_create(&DirectionLabels {
                direction: direction.as_str(),
            })
            .inc_by(bytes);
    }

    pub fn running(&self) -> Running {
        self.0.transfers.inc();
        Running(self.clone())
    }

    pub fn result(&self, brand: Option<&str>, report: &Report) {
        self.0
            .results
            .get_or_create(&BrandLabels {
                brand: brand.unwrap_or(NO_BRAND).to_string(),
            })
            .inc();
        self.0.ping.observe(report.ping_ms);
        self.0.download.observe(report.download_mbps);
        self.0.upload.observe(report.upload_mbps);
    }

    pub fn result_not_stored(&self) {
        self.0.results_not_stored.inc();
    }

    pub fn text(&self) -> Result<String, std::fmt::Error> {
        let mut text = String::new();
        prometheus_text::encode(&mut text, &self.0.registry)?;
        Ok(text)
    }
}

impl Default for Metrics {
    fn default() -> Metrics {
        Metrics::new()
    }
}

impl std::fmt::Debug for Metrics {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Metrics").finish_non_exhaustive()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        (self.0).0.transfers.dec();
    }
}

pub fn routes(metrics: Metrics) -> Router {
    Router::new()
        .route("/metrics", get(scrape))
        .with_state(metrics)
        .method_not_allowed_fallback(answer::method_not_allowed)
        .fallback(answer::not_found)
}

async fn scrape(State(metrics): State<Metrics>) -> Response {
    let Ok(text) = metrics.text() else {
        return answer::plain_error(StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error");
    };
    let mut response = Response::new(axum::body::Body::from(text));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(prometheus_text::CONTENT_TYPE),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;

    fn lines(metrics: &Metrics) -> Vec<String> {
        metrics
            .text()
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(str::to_string)
            .collect()
    }

    fn has(metrics: &Metrics, line: &str) -> bool {
        lines(metrics).iter().any(|got| got == line)
    }

    #[test]
    fn every_counter_is_written_with_the_name_of_the_note() {
        let metrics = Metrics::new();
        metrics.call("/download/{fileName}", 206);
        metrics.unauthorized("expired");
        metrics.moved(Direction::Download, 10);
        metrics.moved(Direction::Upload, 7);
        metrics.moved(Direction::Upload, 3);
        metrics.result(
            Some("brand-a"),
            &Report {
                ping_ms: 23.4,
                download_mbps: 48.21,
                upload_mbps: 11.07,
            },
        );
        metrics.result_not_stored();
        let running = metrics.running();
        for line in [
            "speed_test_calls_total{path=\"/download/{fileName}\",status=\"206\"} 1",
            "speed_test_unauthorized_total{reason=\"expired\"} 1",
            "speed_test_bytes_total{direction=\"download\"} 10",
            "speed_test_bytes_total{direction=\"upload\"} 10",
            "speed_test_transfers 1",
            "speed_test_results_total{brand=\"brand-a\"} 1",
            "speed_test_results_not_stored_total 1",
            "speed_test_result_ping_ms_bucket{le=\"20\"} 0",
            "speed_test_result_ping_ms_bucket{le=\"50\"} 1",
            "speed_test_result_ping_ms_count 1",
            "speed_test_result_download_mbps_bucket{le=\"50\"} 1",
            "speed_test_result_upload_mbps_bucket{le=\"10\"} 0",
            "speed_test_result_upload_mbps_bucket{le=\"20\"} 1",
        ] {
            assert!(has(&metrics, line), "{line} in {:?}", lines(&metrics));
        }
        drop(running);
        assert!(has(&metrics, "speed_test_transfers 0"));
    }

    #[test]
    fn the_buckets_are_those_of_the_note() {
        let metrics = Metrics::new();
        let text = metrics.text().unwrap();
        let bounds = |name: &str| -> Vec<String> {
            text.lines()
                .filter(|line| line.starts_with(&format!("{name}_bucket")))
                .filter_map(|line| line.split('"').nth(1).map(str::to_string))
                .collect()
        };
        assert_eq!(
            bounds("speed_test_result_ping_ms"),
            ["5", "10", "20", "50", "100", "200", "500", "1000", "+Inf"]
        );
        for name in [
            "speed_test_result_download_mbps",
            "speed_test_result_upload_mbps",
        ] {
            assert_eq!(
                bounds(name),
                [
                    "1", "2", "5", "10", "20", "50", "100", "200", "500", "1000", "+Inf"
                ]
            );
        }
    }

    #[test]
    fn a_result_without_a_token_is_counted_for_no_brand() {
        let metrics = Metrics::new();
        let report = Report {
            ping_ms: 1.0,
            download_mbps: 2.0,
            upload_mbps: 3.0,
        };
        metrics.result(None, &report);
        metrics.result(None, &report);
        assert!(has(&metrics, "speed_test_results_total{brand=\"none\"} 2"));
    }

    async fn ask(metrics: Metrics, method: &str, path: &str) -> (StatusCode, String, String) {
        let response = routes(metrics)
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .map(|value| value.to_str().unwrap().to_string())
            .unwrap_or_default();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            content_type,
            String::from_utf8(body.to_vec()).unwrap(),
        )
    }

    #[tokio::test]
    async fn only_get_metrics_is_answered() {
        let metrics = Metrics::new();
        metrics.moved(Direction::Download, 5);
        let (status, content_type, body) = ask(metrics.clone(), "GET", "/metrics").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(content_type, "text/plain; version=0.0.4; charset=utf-8");
        assert!(body.contains("speed_test_bytes_total{direction=\"download\"} 5\n"));
        assert_eq!(
            ask(metrics.clone(), "GET", "/health").await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            ask(metrics.clone(), "GET", "/").await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            ask(metrics, "POST", "/metrics").await.0,
            StatusCode::METHOD_NOT_ALLOWED
        );
    }
}
