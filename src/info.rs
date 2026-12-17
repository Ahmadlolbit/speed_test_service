use std::sync::Arc;

use axum::Router;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use serde::Serialize;

use crate::answer;
use crate::app::Context;
use crate::client_ip;
use crate::config::Config;
use crate::server::Peer;

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Info<'a> {
    pub ip: String,
    pub server: ServerTexts<'a>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ServerTexts<'a> {
    pub location: &'a str,
    pub description: &'a str,
}

pub fn routes(context: &Context) -> Router {
    Router::new()
        .route("/api/info", get(info))
        .with_state(context.config.clone())
}

async fn info(
    State(config): State<Arc<Config>>,
    Extension(Peer(peer)): Extension<Peer>,
    headers: HeaderMap,
) -> Response {
    let ip = client_ip::find(peer.ip(), &headers, &config.trusted_proxies);
    let body = Info {
        ip: ip.to_string(),
        server: ServerTexts {
            location: &config.server_location.default,
            description: &config.server_description.default,
        },
    };
    let mut response = answer::json(StatusCode::OK, &body);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_has_both_texts_even_when_empty() {
        let body = Info {
            ip: "203.0.113.7".to_string(),
            server: ServerTexts {
                location: "",
                description: "",
            },
        };
        assert_eq!(
            serde_json::to_string(&body).unwrap(),
            r#"{"ip":"203.0.113.7","server":{"location":"","description":""}}"#
        );
    }
}
