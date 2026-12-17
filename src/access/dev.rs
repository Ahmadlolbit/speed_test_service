use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::post;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use crate::answer;
use crate::app::Context;
use crate::config::DEV_ISSUER;

pub const DEV_TOKEN_SECONDS: u64 = 300;

#[derive(Clone)]
pub struct DevTokens(Arc<Issuer>);

struct Issuer {
    key: SigningKey,
    url: String,
    audience: String,
}

#[derive(Serialize)]
struct Answer<'a> {
    data: Handed<'a>,
}

#[derive(Serialize)]
struct Handed<'a> {
    url: &'a str,
    token: String,
}

impl DevTokens {
    pub fn from_context(context: &Context) -> Option<DevTokens> {
        let url = context.config.dev_token_url.clone()?;
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).expect("the system gives random bytes");
        context.log.warn(
            "the dev token route is on: anyone who can reach the server gets a token",
            &[],
        );
        Some(DevTokens(Arc::new(Issuer {
            key: SigningKey::from_bytes(&seed),
            url,
            audience: context.config.token_audience.clone(),
        })))
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.0.key.verifying_key()
    }

    pub fn issue(&self, now: SystemTime) -> String {
        let issued_at = now
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_secs())
            .unwrap_or(0);
        let header = URL_SAFE_NO_PAD.encode(json!({"alg": "EdDSA", "typ": "JWT"}).to_string());
        let claims = json!({
            "iss": DEV_ISSUER,
            "aud": self.0.audience,
            "sub": DEV_ISSUER,
            "jti": Uuid::new_v4().to_string(),
            "iat": issued_at,
            "exp": issued_at.saturating_add(DEV_TOKEN_SECONDS),
        });
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        let signed = format!("{header}.{payload}");
        let signature = self.0.key.sign(signed.as_bytes());
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
    }
}

impl std::fmt::Debug for DevTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DevTokens")
            .field("url", &self.0.url)
            .finish_non_exhaustive()
    }
}

pub fn routes(dev: DevTokens) -> Router {
    Router::new()
        .route("/api/dev/token", post(hand_out))
        .with_state(dev)
}

async fn hand_out(State(dev): State<DevTokens>) -> Response {
    let mut response = answer::json(
        StatusCode::OK,
        &Answer {
            data: Handed {
                url: &dev.0.url,
                token: dev.issue(SystemTime::now()),
            },
        },
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::access::Refusal;
    use crate::access::token::Verifier;
    use crate::config::{Config, Vars};
    use crate::log::Log;

    use super::*;

    fn dev_tokens() -> DevTokens {
        let vars: Vars = [
            ("DEV_TOKEN_URL", "https://speedtest.example.com/"),
            ("TOKEN_AUDIENCE", "speed-test-dev"),
        ]
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
        let context = Context {
            config: Arc::new(Config::load(&vars).unwrap()),
            log: Log::new(std::io::sink()),
            store: None,
        };
        DevTokens::from_context(&context).unwrap()
    }

    #[test]
    fn a_dev_token_is_checked_by_the_dev_key_and_lives_300_seconds() {
        let dev = dev_tokens();
        let issued = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let token = dev.issue(issued);
        let verifier = Verifier::new(
            Vec::new(),
            vec!["brand-a".to_string()],
            "speed-test-dev".to_string(),
            Duration::ZERO,
        )
        .with_dev_key(dev.verifying_key());
        let caller = verifier.verify(&token, issued).unwrap();
        assert_eq!(caller.iss, "dev");
        assert_eq!(caller.sub.as_deref(), Some("dev"));
        assert_eq!(caller.expires_at, issued + Duration::from_secs(300));
        assert_eq!(
            verifier.verify(&token, issued + Duration::from_secs(301)),
            Err(Refusal::Expired)
        );
    }

    #[test]
    fn every_dev_token_has_its_own_jti() {
        let dev = dev_tokens();
        let now = SystemTime::now();
        let verifier = Verifier::new(
            Vec::new(),
            Vec::new(),
            "speed-test-dev".to_string(),
            Duration::ZERO,
        )
        .with_dev_key(dev.verifying_key());
        let first = verifier.verify(&dev.issue(now), now).unwrap();
        let second = verifier.verify(&dev.issue(now), now).unwrap();
        assert_ne!(first.jti, second.jti);
    }

    #[test]
    fn each_start_makes_its_own_key() {
        assert_ne!(dev_tokens().verifying_key(), dev_tokens().verifying_key());
    }
}
