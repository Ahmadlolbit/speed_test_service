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
    let languages = languages(&headers);
    let body = Info {
        ip: ip.to_string(),
        server: ServerTexts {
            location: config.server_location.pick(&languages),
            description: config.server_description.pick(&languages),
        },
    };
    let mut response = answer::json(StatusCode::OK, &body);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub fn languages(headers: &HeaderMap) -> Vec<String> {
    let mut weighted: Vec<(String, f64)> = headers
        .get_all(header::ACCEPT_LANGUAGE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(weighted_language)
        .collect();
    weighted.sort_by(|first, second| second.1.total_cmp(&first.1));
    let mut languages: Vec<String> = Vec::new();
    for (language, _) in weighted {
        if !languages.contains(&language) {
            languages.push(language);
        }
    }
    languages
}

fn weighted_language(entry: &str) -> Option<(String, f64)> {
    let mut parts = entry.split(';').map(str::trim);
    let tag = parts.next()?;
    let language = tag.split(['-', '_']).next()?.to_ascii_lowercase();
    if language.is_empty()
        || language == "*"
        || !language.bytes().all(|byte| byte.is_ascii_alphabetic())
    {
        return None;
    }
    let mut weight = 1.0;
    for parameter in parts {
        let Some((name, value)) = parameter.split_once('=') else {
            continue;
        };
        if name.trim().eq_ignore_ascii_case("q") {
            weight = value.trim().parse::<f64>().ok()?;
        }
    }
    (weight > 0.0 && weight <= 1.0).then_some((language, weight))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted(lines: &[&str]) -> Vec<String> {
        let mut headers = HeaderMap::new();
        for line in lines {
            headers.append(
                header::ACCEPT_LANGUAGE,
                HeaderValue::from_str(line).unwrap(),
            );
        }
        languages(&headers)
    }

    #[test]
    fn no_header_gives_no_language() {
        assert!(accepted(&[]).is_empty());
        assert!(accepted(&[""]).is_empty());
    }

    #[test]
    fn a_tag_is_cut_to_its_first_part_in_lower_case() {
        assert_eq!(accepted(&["ar-001"]), ["ar"]);
        assert_eq!(accepted(&["CKB"]), ["ckb"]);
        assert_eq!(accepted(&["zh-Hant-TW"]), ["zh"]);
        assert_eq!(accepted(&["en_US"]), ["en"]);
    }

    #[test]
    fn tags_are_ordered_by_weight_keeping_the_order_of_equal_ones() {
        assert_eq!(
            accepted(&["en;q=0.5, ar-001, ckb;q=0.9, fr"]),
            ["ar", "fr", "ckb", "en"]
        );
        assert_eq!(accepted(&["en;q=0.8,ar;q=0.8"]), ["en", "ar"]);
    }

    #[test]
    fn a_language_is_listed_once_at_its_best_weight() {
        assert_eq!(accepted(&["en-GB;q=0.3, ar;q=0.5, en-US"]), ["en", "ar"]);
    }

    #[test]
    fn zero_weight_star_and_broken_entries_are_dropped() {
        assert_eq!(
            accepted(&["ar;q=0, *, en;q=abc, de;q=2, ;q=1, 12, fr;Q=0.4, ckb ; q = 0.2"]),
            ["fr", "ckb"]
        );
    }

    #[test]
    fn several_header_lines_are_one_list() {
        assert_eq!(accepted(&["en;q=0.1", "ar"]), ["ar", "en"]);
    }

    #[test]
    fn the_texts_follow_the_picked_language() {
        let config = Config::load(
            &[
                ("SERVER_LOCATION", "Example City"),
                ("SERVER_LOCATION_AR", "مدينة تجريبية"),
                ("SERVER_DESCRIPTION", "Example server"),
                ("SERVER_DESCRIPTION_CKB", "ڕاژەکاری تاقیکاری"),
            ]
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect(),
        )
        .unwrap();
        let languages = accepted(&["ckb;q=0.5, ar"]);
        assert_eq!(config.server_location.pick(&languages), "مدينة تجريبية");
        assert_eq!(
            config.server_description.pick(&languages),
            "ڕاژەکاری تاقیکاری"
        );
        let languages = accepted(&["fr"]);
        assert_eq!(config.server_location.pick(&languages), "Example City");
    }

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
