pub mod dev;
pub mod login;
pub mod token;

use std::sync::Arc;
use std::time::SystemTime;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use serde_json::Value;

use crate::answer;
use crate::app::Context;
use crate::call::short_path;
use crate::log::Log;
use crate::metrics::Metrics;

use self::dev::DevTokens;
use self::login::Login;
use self::token::Verifier;

pub use self::token::Caller;

#[derive(Clone, Debug)]
pub struct Access(Arc<Doors>);

#[derive(Debug)]
struct Doors {
    login: Option<Login>,
    tokens: Option<Verifier>,
    log: Log,
    metrics: Metrics,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Missing,
    Malformed,
    Login,
    Signature,
    Expired,
    NotYet,
    Audience,
    Issuer,
}

enum Entry {
    Open,
    Login,
    Token(Caller),
}

impl Refusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Refusal::Missing => "missing",
            Refusal::Malformed => "malformed",
            Refusal::Login => "login",
            Refusal::Signature => "signature",
            Refusal::Expired => "expired",
            Refusal::NotYet => "not_yet",
            Refusal::Audience => "audience",
            Refusal::Issuer => "issuer",
        }
    }
}

impl Access {
    pub fn from_context(context: &Context, dev: Option<&DevTokens>) -> Access {
        let config = &context.config;
        let login = config.basic_auth.as_ref().map(Login::new);
        let verifier = Verifier::new(
            config.token_public_keys.clone(),
            config.token_issuers.clone(),
            config.token_audience.clone(),
            config.token_leeway,
        );
        let tokens = match dev {
            Some(dev) => Some(verifier.with_dev_key(dev.verifying_key())),
            None => (!config.token_public_keys.is_empty()).then_some(verifier),
        };
        if login.is_none() && tokens.is_none() {
            context.log.warn(
                "access is open: no token key, no dev token route and no login are set, so anyone who reaches the server may use it",
                &[],
            );
        }
        Access(Arc::new(Doors {
            login,
            tokens,
            log: context.log.clone(),
            metrics: context.metrics.clone(),
        }))
    }

    pub fn login_only(context: &Context) -> Option<Access> {
        let login = context.config.basic_auth.as_ref().map(Login::new)?;
        Some(Access(Arc::new(Doors {
            login: Some(login),
            tokens: None,
            log: context.log.clone(),
            metrics: context.metrics.clone(),
        })))
    }

    fn check(&self, headers: &HeaderMap, now: SystemTime) -> Result<Entry, Refusal> {
        let doors = &self.0;
        if doors.login.is_none() && doors.tokens.is_none() {
            return Ok(Entry::Open);
        }
        let Some(authorization) = headers.get(header::AUTHORIZATION) else {
            return Err(Refusal::Missing);
        };
        if let (Some(tokens), Some(token)) = (&doors.tokens, bearer(authorization)) {
            return tokens.verify(token, now).map(Entry::Token);
        }
        if let Some(login) = &doors.login
            && login::is_basic(authorization)
        {
            let (username, password) =
                login::credentials(authorization).ok_or(Refusal::Malformed)?;
            return if login.matches(&username, &password) {
                Ok(Entry::Login)
            } else {
                Err(Refusal::Login)
            };
        }
        Err(Refusal::Malformed)
    }

    fn refuse(&self, refusal: Refusal, request: &Request) -> Response {
        let doors = &self.0;
        doors.log.info(
            "unauthorized",
            &[
                ("method", Value::from(request.method().as_str())),
                ("path", Value::from(short_path(request.uri().path()))),
                ("reason", Value::from(refusal.as_str())),
            ],
        );
        doors.metrics.unauthorized(refusal.as_str());
        let message = match (doors.tokens.is_some(), doors.login.is_some()) {
            (true, true) => "The token, or the username and password, is missing or wrong.",
            (true, false) => "The token is missing, wrong or expired.",
            _ => "The username or password is missing or wrong.",
        };
        let mut response = answer::error(StatusCode::UNAUTHORIZED, "unauthenticated", message);
        let headers = response.headers_mut();
        if doors.tokens.is_some() {
            headers.append(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if doors.login.is_some() {
            headers.append(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static("Basic realm=\"Speed Test\""),
            );
        }
        response
    }
}

fn bearer(authorization: &HeaderValue) -> Option<&str> {
    let authorization = authorization.to_str().ok()?;
    let prefix = authorization.get(..7)?;
    prefix
        .eq_ignore_ascii_case("Bearer ")
        .then(|| &authorization[7..])
}

pub async fn guard(State(access): State<Access>, mut request: Request, next: Next) -> Response {
    match access.check(request.headers(), SystemTime::now()) {
        Ok(Entry::Token(caller)) => {
            request.extensions_mut().insert(caller);
            next.run(request).await
        }
        Ok(Entry::Open | Entry::Login) => next.run(request).await,
        Err(refusal) => access.refuse(refusal, &request),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use axum::Router;
    use axum::body::Body;
    use axum::extract::Extension;
    use axum::routing::get;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use http_body_util::BodyExt;
    use serde_json::json;
    use tower::ServiceExt;

    use super::token::tests::{claims, sign, signing_key};
    use super::*;
    use crate::config::{Config, Vars};

    fn context(pairs: &[(&str, &str)]) -> Context {
        let vars: Vars = pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        Context::new(
            Config::load(&vars).unwrap(),
            Log::new(std::io::sink()),
            None,
        )
    }

    async fn caller_seen(context: &Context, authorization: Option<String>) -> (StatusCode, String) {
        let router = Router::new()
            .route(
                "/seen",
                get(|caller: Option<Extension<Caller>>| async move {
                    match caller {
                        Some(Extension(caller)) => format!(
                            "{} {} {:?} {:?}",
                            caller.jti, caller.iss, caller.sub, caller.expires_at
                        ),
                        None => "none".to_string(),
                    }
                }),
            )
            .route_layer(axum::middleware::from_fn_with_state(
                Access::from_context(context, None),
                guard,
            ));
        let mut request = Request::get("/seen");
        if let Some(authorization) = authorization {
            request = request.header(header::AUTHORIZATION, authorization);
        }
        let response = router
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    fn key() -> String {
        STANDARD.encode(signing_key(1).verifying_key().to_bytes())
    }

    #[tokio::test]
    async fn a_verified_token_puts_its_caller_on_the_request() {
        let context = context(&[("TOKEN_PUBLIC_KEYS", &key())]);
        let mut fields = claims();
        let exp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 300;
        fields["exp"] = json!(exp);
        fields["iat"] = json!(exp - 300);
        let token = sign(&signing_key(1), &json!({"alg": "EdDSA"}), &fields);
        let (status, seen) = caller_seen(&context, Some(format!("Bearer {token}"))).await;
        assert_eq!(status, StatusCode::OK);
        let (lower, seen_lower) = caller_seen(&context, Some(format!("bearer {token}"))).await;
        assert_eq!(lower, StatusCode::OK);
        assert_eq!(seen_lower, seen);
        assert_eq!(
            seen,
            format!(
                "0b9e3a4c-5d2f-4e8a-9c1b-7f6d5e4c3b2a brand-a Some(\"100200300\") {:?}",
                UNIX_EPOCH + Duration::from_secs(exp)
            )
        );
    }

    #[tokio::test]
    async fn the_login_and_an_open_server_put_no_caller() {
        let open = context(&[]);
        assert_eq!(
            caller_seen(&open, None).await,
            (StatusCode::OK, "none".to_string())
        );
        let login = context(&[
            ("TOKEN_PUBLIC_KEYS", &key()),
            ("BASIC_AUTH_USERNAME", "user"),
            ("BASIC_AUTH_PASSWORD", "pass"),
        ]);
        assert_eq!(
            caller_seen(&login, Some("Basic dXNlcjpwYXNz".to_string())).await,
            (StatusCode::OK, "none".to_string())
        );
    }

    #[tokio::test]
    async fn a_bearer_token_is_refused_when_only_the_login_is_set() {
        let login = context(&[
            ("BASIC_AUTH_USERNAME", "user"),
            ("BASIC_AUTH_PASSWORD", "pass"),
        ]);
        let (status, _) = caller_seen(&login, Some("Bearer a.b.c".to_string())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    const BACKEND_PUBLIC_KEY: &str = "359xOoSX6fGK//2AvuFu0uapzzXHH/cZkLWT585LTP4=";
    const BACKEND_TOKEN: &str = "eyJhbGciOiJFZERTQSIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJicmFuZC1hIiwiYXVkIjoic3BlZWQtdGVzdCIsInN1YiI6IjAwMDAwMDAwMCIsImp0aSI6IjU0YTBlNmE2LWI5ZGUtNGNjZS1hMmEyLTkxZTNhMTU3NWU5NSIsImlhdCI6MTc5NzQ5MjcxOCwiZXhwIjo0MTAyNDQ0ODAwfQ.hZnfZBUo3F1G8TRZTxAR8krJGlr8QKthBAJTuAOyxo57lJ4JlurkwyAsimMIhuY1ppuaLw5xba02wOaGcyTvCw";

    #[tokio::test]
    async fn a_token_made_by_the_backends_own_code_is_taken() {
        let context = context(&[
            ("TOKEN_PUBLIC_KEYS", BACKEND_PUBLIC_KEY),
            ("TOKEN_ISSUERS", "brand-a,brand-b"),
        ]);
        let (status, seen) = caller_seen(&context, Some(format!("Bearer {BACKEND_TOKEN}"))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            seen,
            format!(
                "54a0e6a6-b9de-4cce-a2a2-91e3a1575e95 brand-a Some(\"000000000\") {:?}",
                UNIX_EPOCH + Duration::from_secs(4_102_444_800)
            )
        );
    }

    #[tokio::test]
    async fn the_backends_token_needs_the_backends_key() {
        let context = context(&[("TOKEN_PUBLIC_KEYS", &key())]);
        let (status, _) = caller_seen(&context, Some(format!("Bearer {BACKEND_TOKEN}"))).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
}
