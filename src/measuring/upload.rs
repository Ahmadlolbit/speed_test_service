use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::post;
use http_body_util::BodyExt;

use crate::answer;
use crate::call::Call;
use crate::checks::{self, Check};
use crate::metrics::Direction;

use super::transfer::Transfers;

const MEBIBYTE: u64 = 1_048_576;

#[derive(Clone)]
struct Uploads {
    limit: u64,
    stall_timeout: Option<Duration>,
    transfers: Transfers,
}

pub fn routes(
    upload_max_bytes: u64,
    stall_timeout: Option<Duration>,
    transfers: Transfers,
) -> Router {
    Router::new()
        .route("/upload", post(upload))
        .with_state(Uploads {
            limit: upload_max_bytes,
            stall_timeout,
            transfers,
        })
}

async fn upload(State(uploads): State<Uploads>, request: Request) -> Response {
    let limit = uploads.limit;
    let call = request.extensions().get::<Call>().cloned();
    let check = request.extensions().get::<Check>().cloned();
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|length| length.to_str().ok())
        .and_then(|length| length.parse::<u64>().ok());
    if declared.is_some_and(|length| length > limit) {
        return too_large(limit);
    }
    let place = match check.map(|check| check.start(Direction::Upload, declared)) {
        None => None,
        Some(Ok(place)) => Some(place),
        Some(Err(mut refused)) => {
            close(&mut refused);
            return refused;
        }
    };
    let transfer = match uploads.transfers.begin(Direction::Upload, None, place) {
        Ok(transfer) => transfer,
        Err(refused) => return refused,
    };

    let mut body = request.into_body();
    let mut received: u64 = 0;
    loop {
        let frame = match uploads.stall_timeout {
            Some(timeout) => match tokio::time::timeout(timeout, body.frame()).await {
                Ok(frame) => frame,
                Err(_) => return stalled(),
            },
            None => body.frame().await,
        };
        match frame {
            None => return empty(StatusCode::NO_CONTENT),
            Some(Err(_)) => return empty(StatusCode::BAD_REQUEST),
            Some(Ok(frame)) => {
                let Some(data) = frame.data_ref() else {
                    continue;
                };
                let length = data.len() as u64;
                received = received.saturating_add(length);
                let within = transfer.moved(length);
                if let Some(call) = &call {
                    call.count(length);
                }
                if received > limit {
                    return too_large(limit);
                }
                if !within {
                    let mut refused = checks::limit_reached();
                    close(&mut refused);
                    return refused;
                }
            }
        }
    }
}

fn empty(status: StatusCode) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = status;
    response
}

fn stalled() -> Response {
    let mut response = answer::error(
        StatusCode::REQUEST_TIMEOUT,
        "stalled",
        "The body stopped arriving.",
    );
    close(&mut response);
    response
}

fn too_large(limit: u64) -> Response {
    let size = if limit.is_multiple_of(MEBIBYTE) {
        format!("{} MiB", limit / MEBIBYTE)
    } else {
        format!("{limit} bytes")
    };
    let mut response = answer::error(
        StatusCode::PAYLOAD_TOO_LARGE,
        "too_large",
        &format!("The body is over {size}."),
    );
    close(&mut response);
    response
}

pub fn close(response: &mut Response) {
    response
        .headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use futures_util::StreamExt;
    use tower::ServiceExt;

    use super::*;
    use crate::metrics::Metrics;

    async fn send(limit: u64, request: Request) -> (StatusCode, Option<String>, String) {
        let response = routes(limit, None, Transfers::new(None, Metrics::new()))
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let connection = response
            .headers()
            .get(header::CONNECTION)
            .map(|value| value.to_str().unwrap().to_string());
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            connection,
            String::from_utf8(body.to_vec()).unwrap(),
        )
    }

    fn post_body(body: Body) -> Request {
        Request::post("/upload").body(body).unwrap()
    }

    #[tokio::test]
    async fn a_body_inside_the_limit_is_read_and_dropped() {
        let (status, connection, body) =
            send(16, post_body(Body::from(Bytes::from_static(&[7; 16])))).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_eq!(connection, None);
        assert_eq!(body, "");
    }

    #[tokio::test]
    async fn a_declared_length_over_the_limit_is_refused_before_reading() {
        let request = Request::post("/upload")
            .header(header::CONTENT_LENGTH, "17")
            .body(Body::empty())
            .unwrap();
        let (status, connection, body) = send(16, request).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(connection.as_deref(), Some("close"));
        assert_eq!(
            body,
            "{\"error\":{\"code\":\"too_large\",\"message\":\"The body is over 16 bytes.\"}}\n"
        );
    }

    #[tokio::test]
    async fn a_body_that_grows_past_the_limit_is_refused() {
        let chunks = futures_util::stream::iter([
            Ok::<_, std::io::Error>(Bytes::from_static(&[1; 10])),
            Ok(Bytes::from_static(&[1; 10])),
        ]);
        let (status, connection, _) = send(16, post_body(Body::from_stream(chunks))).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(connection.as_deref(), Some("close"));
    }

    #[tokio::test]
    async fn a_body_that_breaks_is_400() {
        let chunks = futures_util::stream::iter([
            Ok(Bytes::from_static(&[1; 10])),
            Err(std::io::Error::other("cut")),
        ]);
        let (status, _, body) = send(16, post_body(Body::from_stream(chunks))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, "");
    }

    #[tokio::test(start_paused = true)]
    async fn a_body_that_stops_arriving_is_408() {
        let chunks =
            futures_util::stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(&[1; 10]))])
                .chain(futures_util::stream::pending());
        let response = routes(
            16,
            Some(Duration::from_secs(30)),
            Transfers::new(None, Metrics::new()),
        )
        .oneshot(post_body(Body::from_stream(chunks)))
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT);
        assert_eq!(response.headers()[header::CONNECTION], "close");
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            body,
            "{\"error\":{\"code\":\"stalled\",\"message\":\"The body stopped arriving.\"}}\n"
        );
    }

    fn check(upload_bytes: u64) -> crate::checks::Check {
        let caller = crate::access::Caller {
            jti: uuid::Uuid::from_u128(1),
            iss: "brand-a".to_string(),
            sub: None,
            expires_at: std::time::SystemTime::now() + Duration::from_secs(300),
        };
        let limits = crate::checks::Limits {
            download_bytes: None,
            upload_bytes: Some(upload_bytes),
            transfers: None,
        };
        crate::checks::Checks::new(limits, Duration::ZERO).enter(
            &caller,
            std::time::SystemTime::now(),
            tokio::time::Instant::now(),
        )
    }

    #[tokio::test]
    async fn a_body_without_a_length_that_passes_the_check_is_429() {
        let check = check(15);
        let chunks = futures_util::stream::iter([
            Ok::<_, std::io::Error>(Bytes::from_static(&[1; 10])),
            Ok(Bytes::from_static(&[1; 10])),
        ]);
        let mut request = post_body(Body::from_stream(chunks));
        request.extensions_mut().insert(check.clone());
        let (status, connection, body) = send(100, request).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(connection.as_deref(), Some("close"));
        assert!(body.contains("\"limit_reached\""), "{body}");
        assert_eq!(check.moved().upload, 20);
    }

    #[tokio::test]
    async fn a_length_that_passes_the_check_is_429_before_reading() {
        let check = check(15);
        let mut request = Request::post("/upload")
            .header(header::CONTENT_LENGTH, "16")
            .body(Body::from(Bytes::from_static(&[1; 16])))
            .unwrap();
        request.extensions_mut().insert(check.clone());
        let (status, connection, _) = send(100, request).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(connection.as_deref(), Some("close"));
        assert_eq!(check.moved().upload, 0);
        let mut request = Request::post("/upload")
            .header(header::CONTENT_LENGTH, "15")
            .body(Body::from(Bytes::from_static(&[1; 15])))
            .unwrap();
        request.extensions_mut().insert(check.clone());
        assert_eq!(send(100, request).await.0, StatusCode::NO_CONTENT);
        assert_eq!(check.moved().upload, 15);
    }

    #[tokio::test]
    async fn the_upload_limit_answers_before_the_check() {
        let check = check(5);
        let mut request = Request::post("/upload")
            .header(header::CONTENT_LENGTH, "17")
            .body(Body::empty())
            .unwrap();
        request.extensions_mut().insert(check);
        assert_eq!(send(16, request).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn the_message_names_a_whole_limit_in_mib() {
        let request = Request::post("/upload")
            .header(header::CONTENT_LENGTH, "16777217")
            .body(Body::empty())
            .unwrap();
        let (_, _, body) = send(16 * MEBIBYTE, request).await;
        assert_eq!(
            body,
            "{\"error\":{\"code\":\"too_large\",\"message\":\"The body is over 16 MiB.\"}}\n"
        );
    }
}
