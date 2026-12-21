use axum::body::Body;
use axum::http::{HeaderValue, Method, StatusCode, Uri, header};
use axum::response::Response;
use serde::Serialize;

#[derive(Serialize)]
struct ErrorBody<'a> {
    error: ErrorDetail<'a>,
}

#[derive(Serialize)]
struct ErrorDetail<'a> {
    code: &'a str,
    message: &'a str,
}

pub fn json(status: StatusCode, body: &impl Serialize) -> Response {
    let Ok(mut bytes) = serde_json::to_vec(body) else {
        return plain_error(StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error");
    };
    bytes.push(b'\n');
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

pub fn error(status: StatusCode, code: &str, message: &str) -> Response {
    json(
        status,
        &ErrorBody {
            error: ErrorDetail { code, message },
        },
    )
}

pub async fn not_found(method: Method, uri: Uri) -> Response {
    let path = uri.path();
    let clean = clean_path(path);
    if method != Method::CONNECT && path.starts_with('/') && clean != path {
        let location = match uri.query() {
            Some(query) => format!("{clean}?{query}"),
            None => clean,
        };
        return redirect(&method, &location);
    }
    plain_error(StatusCode::NOT_FOUND, "404 page not found")
}

pub async fn method_not_allowed() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

pub fn finish(response: Response) -> Response {
    if response.status() != StatusCode::METHOD_NOT_ALLOWED
        || response.headers().contains_key(header::CONTENT_TYPE)
    {
        return response;
    }
    let allow = response.headers().get(header::ALLOW).and_then(|allow| {
        let methods: Vec<&str> = allow.to_str().ok()?.split(',').map(str::trim).collect();
        HeaderValue::from_str(&methods.join(", ")).ok()
    });
    let mut finished = plain_error(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
    if let Some(allow) = allow {
        finished.headers_mut().insert(header::ALLOW, allow);
    }
    finished
}

pub fn plain_error(status: StatusCode, text: &str) -> Response {
    let mut response = Response::new(Body::from(format!("{text}\n")));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

fn redirect(method: &Method, location: &str) -> Response {
    let readable = method == Method::GET || method == Method::HEAD;
    let body = if readable {
        Body::from(format!(
            "<a href=\"{}\">Temporary Redirect</a>.\n\n",
            escape_html(location)
        ))
    } else {
        Body::empty()
    };
    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::TEMPORARY_REDIRECT;
    if let Ok(location) = HeaderValue::from_str(location) {
        response.headers_mut().insert(header::LOCATION, location);
    }
    if readable {
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
    }
    response
}

fn clean_path(path: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            segment => segments.push(segment),
        }
    }
    let mut clean = format!("/{}", segments.join("/"));
    if path.ends_with('/') && clean != "/" {
        clean.push('/');
    }
    clean
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&#34;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    async fn body(response: Response) -> String {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn json_is_compact_with_a_newline_at_the_end() {
        let response = json(StatusCode::OK, &serde_json::json!({"a": [1, 2]}));
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        assert_eq!(body(response).await, "{\"a\":[1,2]}\n");
    }

    #[tokio::test]
    async fn an_error_has_the_shape_go_writes() {
        let response = error(
            StatusCode::NOT_FOUND,
            "unknown_file",
            "No test file has this name.",
        );
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        assert_eq!(
            body(response).await,
            "{\"error\":{\"code\":\"unknown_file\",\"message\":\"No test file has this name.\"}}\n"
        );
    }

    #[tokio::test]
    async fn a_plain_error_is_the_text_go_writes() {
        let response = plain_error(StatusCode::NOT_FOUND, "404 page not found");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/plain; charset=utf-8"
        );
        assert_eq!(
            response.headers()[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
        assert_eq!(body(response).await, "404 page not found\n");
    }

    #[test]
    fn a_path_is_cleaned_as_go_cleans_it() {
        let cases = [
            ("/health", "/health"),
            ("//health", "/health"),
            ("/./health", "/health"),
            ("/a/../health", "/health"),
            ("/../health", "/health"),
            ("/health/", "/health/"),
            ("/a//b/", "/a/b/"),
            ("/", "/"),
            ("//", "/"),
        ];
        for (path, want) in cases {
            assert_eq!(clean_path(path), want, "{path}");
        }
    }

    #[tokio::test]
    async fn a_path_that_is_not_clean_is_sent_to_the_clean_one() {
        let response = not_found(Method::GET, "//health?x=1".parse().unwrap()).await;
        assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
        assert_eq!(response.headers()[header::LOCATION], "/health?x=1");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        assert_eq!(
            body(response).await,
            "<a href=\"/health?x=1\">Temporary Redirect</a>.\n\n"
        );
    }

    #[tokio::test]
    async fn a_redirect_of_a_post_has_no_body() {
        let response = not_found(Method::POST, "//upload".parse().unwrap()).await;
        assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
        assert_eq!(response.headers()[header::LOCATION], "/upload");
        assert!(!response.headers().contains_key(header::CONTENT_TYPE));
        assert_eq!(body(response).await, "");
    }

    #[tokio::test]
    async fn a_clean_unknown_path_is_404() {
        let response = not_found(Method::GET, "/ping".parse().unwrap()).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_405_gets_the_go_text_and_allow_list() {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
        response
            .headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static("GET,HEAD"));
        let response = finish(response);
        assert_eq!(response.headers()[header::ALLOW], "GET, HEAD");
        assert_eq!(
            response.headers()[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
        assert_eq!(body(response).await, "Method Not Allowed\n");
    }

    #[tokio::test]
    async fn other_answers_pass_unchanged() {
        let response = finish(Response::new(Body::from("OK")));
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(response).await, "OK");
    }
}
