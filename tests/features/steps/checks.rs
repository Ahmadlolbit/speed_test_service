use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use cucumber::{given, then, when};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::steps::calls::call_lines;
use crate::steps::sdk::random_bytes;
use crate::steps::tokens::{claims, now, send_with_token, token};
use crate::world::{Outcome, Service, WAIT_LIMIT};

const TEST_KEY: [u8; 32] = [7; 32];
const CHUNK: usize = 64 << 10;

#[given(regex = r"^the app holds a token of the test key$")]
fn the_app_holds_a_token(service: &mut Service) {
    service.token = Some(token(&TEST_KEY, claims(now() + 300)));
}

#[when(regex = r"^(GET|HEAD|POST) (\S+) arrives with the same token$")]
async fn arrives_with_the_same_token(
    service: &mut Service,
    method: String,
    path: String,
) -> Outcome {
    let token = held_token(service)?;
    send_with_token(service, &method, &path, token).await
}

#[when(regex = r#"^(GET|HEAD) (\S+) arrives with the range "([^"]*)" and the same token$"#)]
async fn arrives_with_a_range_and_the_same_token(
    service: &mut Service,
    method: String,
    path: String,
    range: String,
) -> Outcome {
    let headers = [bearer(service)?, ("Range".to_string(), range)];
    service.send(&method, &path, &headers, Vec::new()).await
}

#[when(regex = r"^POST /upload arrives with (\d+) random bytes and the same token$")]
async fn an_upload_arrives_with_the_same_token(service: &mut Service, size: usize) -> Outcome {
    let headers = [bearer(service)?];
    service
        .send("POST", "/upload", &headers, random_bytes(size))
        .await
}

#[when(regex = r"^(\d+) downloads of (\S+) arrive at once with the same token$")]
async fn downloads_at_once(service: &mut Service, count: usize, file: String) -> Outcome {
    let url = format!("http://{}/download/{file}", service.addr);
    let authorization = bearer(service)?.1;
    let calls = (0..count).map(|_| {
        let request = client()
            .get(url.clone())
            .header("Authorization", authorization.clone());
        async move {
            let answer = request.send().await.map_err(|error| error.to_string())?;
            let status = answer.status().as_u16();
            answer.bytes().await.map_err(|error| error.to_string())?;
            Ok::<u16, String>(status)
        }
    });
    service.statuses = futures_util::future::join_all(calls)
        .await
        .into_iter()
        .collect::<Result<_, _>>()?;
    Ok(())
}

#[when(regex = r"^(\d+) uploads of (\d+) bytes arrive at once with the same token$")]
async fn uploads_at_once(service: &mut Service, count: usize, size: usize) -> Outcome {
    let url = format!("http://{}/upload", service.addr);
    let authorization = bearer(service)?.1;
    let calls = (0..count).map(|_| {
        let request = client()
            .post(url.clone())
            .header("Authorization", authorization.clone())
            .body(random_bytes(size));
        async move {
            let answer = request.send().await.map_err(|error| error.to_string())?;
            Ok::<u16, String>(answer.status().as_u16())
        }
    });
    service.statuses = futures_util::future::join_all(calls)
        .await
        .into_iter()
        .collect::<Result<_, _>>()?;
    Ok(())
}

#[then(regex = r"^(\d+) of them answer (\d+)$")]
fn of_them_answer(service: &mut Service, want: usize, status: u16) -> Outcome {
    let got = service
        .statuses
        .iter()
        .filter(|got| **got == status)
        .count();
    if got == want {
        Ok(())
    } else {
        Err(format!(
            "{got} answered {status}, want {want}: {:?}",
            service.statuses
        ))
    }
}

#[when(
    regex = r#"^(\d+) connections? with the same token asks? for the range "([^"]*)" of (\S+) and reads? nothing$"#
)]
async fn connections_hold_downloads(
    service: &mut Service,
    count: usize,
    range: String,
    file: String,
) -> Outcome {
    let authorization = bearer(service)?.1;
    for _ in 0..count {
        let mut stream = TcpStream::connect(service.addr)
            .await
            .map_err(|error| error.to_string())?;
        let request = format!(
            "GET /download/{file} HTTP/1.1\r\nHost: speedtest.example.com\r\nAuthorization: {authorization}\r\nRange: {range}\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|error| error.to_string())?;
        let mut head = [0u8; 12];
        tokio::time::timeout(WAIT_LIMIT, stream.read_exact(&mut head))
            .await
            .map_err(|_| "no answer arrived".to_string())?
            .map_err(|error| error.to_string())?;
        if &head != b"HTTP/1.1 206" {
            return Err(format!(
                "the held download answered {:?}",
                String::from_utf8_lossy(&head)
            ));
        }
        service.held.push(stream);
    }
    Ok(())
}

#[when(regex = r"^the held connections are closed$")]
fn the_held_connections_are_closed(service: &mut Service) {
    service.held.clear();
}

#[when(regex = r"^a connection with the same token sends a chunked upload of (\d+) bytes$")]
async fn a_chunked_upload(service: &mut Service, size: usize) -> Outcome {
    let authorization = bearer(service)?.1;
    service.connect().await?;
    let head = format!(
        "POST /upload HTTP/1.1\r\nHost: speedtest.example.com\r\nAuthorization: {authorization}\r\nTransfer-Encoding: chunked\r\n\r\n"
    );
    let connection = service.connection()?;
    connection.send(head.as_bytes()).await?;
    let mut left = size;
    while left > 0 {
        let length = left.min(CHUNK);
        let mut chunk = format!("{length:x}\r\n").into_bytes();
        chunk.extend_from_slice(&random_bytes(length));
        chunk.extend_from_slice(b"\r\n");
        match tokio::time::timeout(Duration::from_secs(2), connection.send(&chunk)).await {
            Ok(Ok(())) => left -= length,
            _ => return Ok(()),
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), connection.send(b"0\r\n\r\n")).await;
    Ok(())
}

#[then(regex = r"^the call line for (GET|HEAD|POST) (\S+) carries the test id of the token$")]
fn the_call_line_carries_the_test_id(
    service: &mut Service,
    method: String,
    path: String,
) -> Outcome {
    let test_id = test_id(service)?;
    let lines = call_lines(service);
    let line = lines
        .iter()
        .find(|line| line["method"] == method.as_str() && line["path"] == path.as_str())
        .ok_or_else(|| format!("the log has no call line for {method} {path}"))?;
    if line["test_id"] == test_id.as_str() {
        Ok(())
    } else {
        Err(format!(
            "the call line is {line}, want the test id {test_id}"
        ))
    }
}

#[then(regex = r"^no call line carries a test id$")]
fn no_call_line_carries_a_test_id(service: &mut Service) -> Outcome {
    match call_lines(service)
        .into_iter()
        .find(|line| line.get("test_id").is_some())
    {
        Some(line) => Err(format!("the call line {line} carries a test id")),
        None => Ok(()),
    }
}

pub fn test_id(service: &Service) -> Result<String, String> {
    let token = service
        .token
        .as_deref()
        .ok_or_else(|| "no token was sent".to_string())?;
    token
        .split('.')
        .nth(1)
        .and_then(|payload| URL_SAFE_NO_PAD.decode(payload).ok())
        .and_then(|payload| serde_json::from_slice::<Value>(&payload).ok())
        .and_then(|claims| claims["jti"].as_str().map(str::to_string))
        .ok_or_else(|| format!("the token has no jti: {token}"))
}

fn held_token(service: &Service) -> Result<String, String> {
    service
        .token
        .clone()
        .ok_or_else(|| "the app holds no token".to_string())
}

fn bearer(service: &Service) -> Result<(String, String), String> {
    Ok((
        "Authorization".to_string(),
        format!("Bearer {}", held_token(service)?),
    ))
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .http1_only()
        .no_proxy()
        .timeout(WAIT_LIMIT)
        .build()
        .expect("a client")
}

const GOOD_RESULT: &str = r#"{"ping_ms":23.4,"download_mbps":48.21,"upload_mbps":11.07}"#;
const BACKEND_PUBLIC_KEY: &str = "359xOoSX6fGK//2AvuFu0uapzzXHH/cZkLWT585LTP4=";
const BACKEND_TOKEN: &str = "eyJhbGciOiJFZERTQSIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJicmFuZC1hIiwiYXVkIjoic3BlZWQtdGVzdCIsInN1YiI6IjAwMDAwMDAwMCIsImp0aSI6IjU0YTBlNmE2LWI5ZGUtNGNjZS1hMmEyLTkxZTNhMTU3NWU5NSIsImlhdCI6MTc5NzQ5MjcxOCwiZXhwIjo0MTAyNDQ0ODAwfQ.hZnfZBUo3F1G8TRZTxAR8krJGlr8QKthBAJTuAOyxo57lJ4JlurkwyAsimMIhuY1ppuaLw5xba02wOaGcyTvCw";

#[given(regex = r"^the service takes tokens signed by the backend's key$")]
fn the_service_takes_the_backends_tokens(service: &mut Service) {
    service.set("TOKEN_PUBLIC_KEYS", BACKEND_PUBLIC_KEY);
    service.set("TOKEN_ISSUERS", "brand-a,brand-b");
}

#[given(regex = r"^the app holds the token made by the backend's own code$")]
fn the_app_holds_the_backends_token(service: &mut Service) {
    service.token = Some(BACKEND_TOKEN.to_string());
}

#[when(regex = r"^the app keeps the token of the last answer$")]
fn the_app_keeps_the_token_of_the_last_answer(service: &mut Service) -> Outcome {
    let answer: Value = serde_json::from_slice(&service.answer()?.body)
        .map_err(|error| format!("the last answer is not JSON: {error}"))?;
    let token = answer["data"]["token"]
        .as_str()
        .ok_or_else(|| format!("the last answer has no token: {answer}"))?;
    service.token = Some(token.to_string());
    Ok(())
}

#[when(regex = r"^a good result arrives with the same token$")]
async fn a_good_result_arrives_with_the_same_token(service: &mut Service) -> Outcome {
    let headers = [bearer(service)?];
    service
        .send(
            "POST",
            "/api/results",
            &headers,
            GOOD_RESULT.as_bytes().to_vec(),
        )
        .await
}

#[when(regex = r"^POST /api/results arrives with the body and the same token:$")]
async fn a_result_arrives_with_the_body_and_the_same_token(
    service: &mut Service,
    #[step] step: &cucumber::gherkin::Step,
) -> Outcome {
    let body = step
        .docstring
        .clone()
        .map(|text| text.trim().to_string())
        .ok_or_else(|| "the step has no text".to_string())?;
    let headers = [bearer(service)?];
    service
        .send("POST", "/api/results", &headers, body.into_bytes())
        .await
}

#[when(regex = r"^(\d+) good results arrive at once with the same token$")]
async fn good_results_at_once(service: &mut Service, count: usize) -> Outcome {
    let url = format!("http://{}/api/results", service.addr);
    let authorization = bearer(service)?.1;
    let calls = (0..count).map(|_| {
        let request = client()
            .post(url.clone())
            .header("Authorization", authorization.clone())
            .body(GOOD_RESULT);
        async move {
            let answer = request.send().await.map_err(|error| error.to_string())?;
            Ok::<u16, String>(answer.status().as_u16())
        }
    });
    service.statuses = futures_util::future::join_all(calls)
        .await
        .into_iter()
        .collect::<Result<_, _>>()?;
    Ok(())
}

#[then(regex = r#"^the log has (\d+) lines? "(.*)"$"#)]
fn the_log_has_lines(service: &mut Service, want: usize, msg: String) -> Outcome {
    let got = service
        .log
        .lines()
        .iter()
        .filter(|line| line["msg"] == msg.as_str())
        .count();
    if got == want {
        Ok(())
    } else {
        Err(format!(
            "the log has {got} lines {msg:?}, want {want}: {}",
            service.log.text()
        ))
    }
}

#[then(regex = r#"^the "(\w+)" line carries the test id of the token$"#)]
fn the_line_carries_the_test_id(service: &mut Service, msg: String) -> Outcome {
    let test_id = test_id(service)?;
    let lines = service.log.lines();
    let line = lines
        .iter()
        .find(|line| line["msg"] == msg.as_str())
        .ok_or_else(|| format!("the log has no {msg:?} line"))?;
    if line["test_id"] == test_id.as_str() {
        Ok(())
    } else {
        Err(format!(
            "the {msg:?} line is {line}, want the test id {test_id}"
        ))
    }
}

#[when(
    regex = r"^a good result arrives with the same token, and another one (\d+) seconds? later that is answered at once$"
)]
async fn a_result_and_another_one_later(service: &mut Service, seconds: u64) -> Outcome {
    let url = format!("http://{}/api/results", service.addr);
    let authorization = bearer(service)?.1;
    let send = |client: reqwest::Client| {
        let request = client
            .post(url.clone())
            .header("Authorization", authorization.clone())
            .body(GOOD_RESULT);
        async move {
            let answer = request.send().await.map_err(|error| error.to_string())?;
            Ok::<u16, String>(answer.status().as_u16())
        }
    };
    let first = tokio::spawn(send(client()));
    tokio::time::sleep(Duration::from_secs(seconds)).await;
    let sent = std::time::Instant::now();
    let second = send(client()).await?;
    let took = sent.elapsed();
    if took > Duration::from_millis(500) {
        return Err(format!("the second one took {took:?} to be answered"));
    }
    let first = first.await.map_err(|error| error.to_string())??;
    service.statuses = vec![first, second];
    Ok(())
}

#[then(regex = r"^the first answers (\d+) and the second (\d+)$")]
fn the_first_and_the_second_answer(service: &mut Service, first: u16, second: u16) -> Outcome {
    if service.statuses == [first, second] {
        Ok(())
    } else {
        Err(format!(
            "the answers were {:?}, want [{first}, {second}]",
            service.statuses
        ))
    }
}
