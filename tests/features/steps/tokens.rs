use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use cucumber::{given, then, when};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};

use crate::world::{Outcome, Service};

const TEST_KEY: [u8; 32] = [7; 32];
const OTHER_KEY: [u8; 32] = [8; 32];

#[given(regex = r"^the service takes tokens signed by the test key$")]
fn the_service_takes_tokens_signed_by_the_test_key(service: &mut Service) {
    service.set("TOKEN_PUBLIC_KEYS", &public_key(&TEST_KEY));
}

#[when(regex = r"^(GET|HEAD|POST) (\S+) arrives with a token of the test key$")]
async fn arrives_with_a_token_of_the_test_key(
    service: &mut Service,
    method: String,
    path: String,
) -> Outcome {
    let token = token(&TEST_KEY, claims(now() + 300));
    send_with_token(service, &method, &path, token).await
}

#[when(
    regex = r"^(GET|HEAD|POST) (\S+) arrives with a token of the test key that ended (\d+) seconds ago$"
)]
async fn arrives_with_an_ended_token(
    service: &mut Service,
    method: String,
    path: String,
    ago: u64,
) -> Outcome {
    let token = token(&TEST_KEY, claims(now() - ago));
    send_with_token(service, &method, &path, token).await
}

#[when(
    regex = r"^(GET|HEAD|POST) (\S+) arrives with a token of the test key that starts in (\d+) seconds$"
)]
async fn arrives_with_a_token_that_starts_later(
    service: &mut Service,
    method: String,
    path: String,
    later: u64,
) -> Outcome {
    let starts = now() + later;
    let mut claims = claims(starts + 300);
    claims["nbf"] = json!(starts);
    let token = token(&TEST_KEY, claims);
    send_with_token(service, &method, &path, token).await
}

#[when(regex = r"^(GET|HEAD|POST) (\S+) arrives with a token of another key$")]
async fn arrives_with_a_token_of_another_key(
    service: &mut Service,
    method: String,
    path: String,
) -> Outcome {
    let token = token(&OTHER_KEY, claims(now() + 300));
    send_with_token(service, &method, &path, token).await
}

#[when(regex = r#"^(GET|HEAD|POST) (\S+) arrives with a token of the test key with the claims:$"#)]
async fn arrives_with_a_token_with_the_claims(
    service: &mut Service,
    method: String,
    path: String,
    #[step] step: &cucumber::gherkin::Step,
) -> Outcome {
    let mut claims = claims(now() + 300);
    let table = step
        .table
        .as_ref()
        .ok_or_else(|| "the step has no table".to_string())?;
    for row in table.rows.iter().skip(1) {
        let value: Value = serde_json::from_str(&row[1])
            .map_err(|error| format!("{} is not JSON: {error}", row[1]))?;
        if value.is_null() {
            claims.as_object_mut().map(|claims| claims.remove(&row[0]));
        } else {
            claims[&row[0]] = value;
        }
    }
    send_with_token(service, &method, &path, token(&TEST_KEY, claims)).await
}

#[then(regex = r"^the log holds no part of the token$")]
fn the_log_holds_no_part_of_the_token(service: &mut Service) -> Outcome {
    let token = service
        .token
        .clone()
        .ok_or_else(|| "no token was sent".to_string())?;
    let log = service.log.text();
    for part in token.split('.') {
        if log.contains(part) {
            return Err(format!("the log holds {part:?}: {log}"));
        }
    }
    Ok(())
}

#[then(regex = r#"^the header (\S+) has the values "(.*)" and "(.*)"$"#)]
fn the_header_has_the_values(
    service: &mut Service,
    name: String,
    first: String,
    second: String,
) -> Outcome {
    let got: Vec<String> = service
        .answer()?
        .headers
        .get_all(&name)
        .iter()
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
        .collect();
    if got == [first.clone(), second.clone()] {
        Ok(())
    } else {
        Err(format!(
            "the header {name} has {got:?}, want [{first:?}, {second:?}]"
        ))
    }
}

pub async fn send_with_token(
    service: &mut Service,
    method: &str,
    path: &str,
    token: String,
) -> Outcome {
    service.token = Some(token.clone());
    let headers = [("Authorization".to_string(), format!("Bearer {token}"))];
    service.send(method, path, &headers, Vec::new()).await
}

pub fn public_key(seed: &[u8; 32]) -> String {
    STANDARD.encode(SigningKey::from_bytes(seed).verifying_key().to_bytes())
}

pub fn claims(exp: u64) -> Value {
    json!({
        "iss": "brand-a",
        "aud": "speed-test",
        "sub": "100200300",
        "jti": uuid::Uuid::new_v4().to_string(),
        "iat": exp.saturating_sub(300),
        "exp": exp,
    })
}

pub fn token(seed: &[u8; 32], claims: Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(json!({"alg": "EdDSA", "typ": "JWT"}).to_string());
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    let signed = format!("{header}.{payload}");
    let signature = SigningKey::from_bytes(seed).sign(signed.as_bytes());
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

#[when(regex = r"^(GET|HEAD|POST) (\S+) arrives with the token of the last answer$")]
async fn arrives_with_the_token_of_the_last_answer(
    service: &mut Service,
    method: String,
    path: String,
) -> Outcome {
    let answer: Value = serde_json::from_slice(&service.answer()?.body)
        .map_err(|error| format!("the last answer is not JSON: {error}"))?;
    let token = answer["data"]["token"]
        .as_str()
        .ok_or_else(|| format!("the last answer has no token: {answer}"))?
        .to_string();
    send_with_token(service, &method, &path, token).await
}

#[when(regex = r"^(GET|HEAD|POST) (\S+) arrives with a token of the test key for the dev issuer$")]
async fn arrives_with_a_test_key_token_for_dev(
    service: &mut Service,
    method: String,
    path: String,
) -> Outcome {
    let mut claims = claims(now() + 300);
    claims["iss"] = json!("dev");
    send_with_token(service, &method, &path, token(&TEST_KEY, claims)).await
}

#[then(regex = r#"^the field (\S+) of the answer is "(.*)"$"#)]
fn the_field_of_the_answer_is(service: &mut Service, pointer: String, want: String) -> Outcome {
    let answer: Value = serde_json::from_slice(&service.answer()?.body)
        .map_err(|error| format!("the answer is not JSON: {error}"))?;
    match answer.pointer(&pointer).and_then(Value::as_str) {
        Some(got) if got == want => Ok(()),
        got => Err(format!(
            "the field {pointer} is {got:?}, want {want:?}: {answer}"
        )),
    }
}

#[then(regex = r"^the token of the answer was signed for the dev issuer$")]
fn the_token_of_the_answer_is_for_dev(service: &mut Service) -> Outcome {
    let answer: Value = serde_json::from_slice(&service.answer()?.body)
        .map_err(|error| format!("the answer is not JSON: {error}"))?;
    let token = answer["data"]["token"].as_str().unwrap_or_default();
    let payload = token
        .split('.')
        .nth(1)
        .and_then(|payload| URL_SAFE_NO_PAD.decode(payload).ok())
        .and_then(|payload| serde_json::from_slice::<Value>(&payload).ok())
        .ok_or_else(|| format!("the token has no payload: {token}"))?;
    let lifetime = payload["exp"].as_u64().unwrap_or(0) - payload["iat"].as_u64().unwrap_or(0);
    if payload["iss"] == "dev"
        && payload["sub"] == "dev"
        && payload["aud"] == "speed-test"
        && lifetime == 300
    {
        Ok(())
    } else {
        Err(format!("the token holds {payload}"))
    }
}
