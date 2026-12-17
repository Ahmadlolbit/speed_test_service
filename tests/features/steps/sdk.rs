use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use cucumber::{then, when};
use serde_json::Value;

use crate::steps::login::basic;
use crate::steps::upload::cut_upload;
use crate::world::{Outcome, Service, WAIT_LIMIT};

pub const SDK_UPLOAD_HEADERS: [(&str, &str); 2] = [
    ("Content-Type", "application/octet-stream"),
    ("X-Speedcheck-Light", "1"),
];

#[when(regex = r"^(GET|POST) (\S+) arrives as the SDK sends it(?: without credentials)?$")]
async fn arrives_as_the_sdk_sends_it(
    service: &mut Service,
    method: String,
    path: String,
) -> Outcome {
    send_as_the_sdk(service, &method, &path, Vec::new()).await
}

pub async fn send_as_the_sdk(
    service: &mut Service,
    method: &str,
    path: &str,
    mut headers: Vec<(String, String)>,
) -> Outcome {
    headers.push(("Cache-Control".to_string(), "no-store".to_string()));
    if path.starts_with("/download/") {
        headers.push(("Range".to_string(), "bytes=0-65535".to_string()));
    }
    let mut body = Vec::new();
    if path == "/upload" {
        headers.extend(
            SDK_UPLOAD_HEADERS
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string())),
        );
        body = random_bytes(65536);
    }
    service.send(method, path, &headers, body).await
}

pub fn random_bytes(size: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; size];
    getrandom::fill(&mut bytes).expect("random bytes");
    bytes
}

const SDK_WORKERS: usize = 20;
const SDK_WARM_UP_PINGS: usize = 5;
const SDK_PINGS: usize = 12;
const SDK_CHUNK: u64 = 6 << 20;
const SDK_CUT_READ: u64 = 64 << 10;
const SDK_FIRST_UPLOAD: usize = 4 << 20;
const SDK_SECOND_UPLOAD: usize = 8 << 20;
const SDK_CUT_UPLOAD_SENT: usize = 1 << 20;

#[derive(Clone, Debug)]
pub struct SdkAnswer {
    method: String,
    path: String,
    asked_range: String,
    cut: bool,
    status: u16,
    content_range: String,
    read: u64,
}

#[derive(Clone)]
struct SdkRun {
    addr: SocketAddr,
    client: reqwest::Client,
    headers: Vec<(String, String)>,
    answers: Arc<Mutex<Vec<SdkAnswer>>>,
    errors: Arc<Mutex<Vec<String>>>,
}

#[when(regex = r"^SDK (1\.0\.3|1\.1\.0) runs a full test$")]
async fn the_sdk_runs_a_full_test(service: &mut Service, version: String) -> Outcome {
    let mut headers = vec![("Cache-Control".to_string(), "no-store".to_string())];
    if let (Some(username), Some(password)) = (
        service.settings.get("BASIC_AUTH_USERNAME"),
        service.settings.get("BASIC_AUTH_PASSWORD"),
    ) && !username.is_empty()
    {
        headers.push(basic(username, password));
    }
    let run = SdkRun {
        addr: service.addr,
        client: reqwest::Client::builder()
            .http1_only()
            .no_proxy()
            .pool_max_idle_per_host(32)
            .timeout(WAIT_LIMIT)
            .build()
            .map_err(|error| error.to_string())?,
        headers,
        answers: Arc::default(),
        errors: Arc::default(),
    };

    run.call("HEAD", "/health", &[], Vec::new(), 0).await;
    let sizes = run.files().await?;
    for _ in 0..SDK_WARM_UP_PINGS + SDK_PINGS {
        run.call("GET", "/health", &[], Vec::new(), 0).await;
    }
    run.call(
        "GET",
        "/download/test-1MB.bin",
        &[("Range", "bytes=0-262143".to_string())],
        Vec::new(),
        0,
    )
    .await;
    run.call(
        "GET",
        "/download/test-5MB.bin",
        &[("Range", "bytes=0-4194303".to_string())],
        Vec::new(),
        0,
    )
    .await;

    let files = ["test-500MB.bin", "test-1024MB.bin"];
    let mut workers = tokio::task::JoinSet::new();
    for worker in 0..SDK_WORKERS {
        let run = run.clone();
        let name = files[worker % files.len()];
        let size = sizes.get(name).copied().unwrap_or(0);
        workers.spawn(async move {
            let path = format!("/download/{name}");
            run.call("GET", &path, &[("Range", range_of(size))], Vec::new(), 0)
                .await;
            run.call(
                "GET",
                &path,
                &[("Range", range_of(size))],
                Vec::new(),
                SDK_CUT_READ,
            )
            .await;
        });
    }
    workers.join_all().await;

    let first_upload = random_bytes(SDK_FIRST_UPLOAD);
    let second_upload = random_bytes(SDK_SECOND_UPLOAD);
    let mut workers = tokio::task::JoinSet::new();
    for _ in 0..SDK_WORKERS {
        let run = run.clone();
        let first_upload = first_upload.clone();
        let second_upload = second_upload.clone();
        let version = version.clone();
        workers.spawn(async move {
            run.upload(first_upload).await;
            if version == "1.1.0" {
                if let Err(error) = cut_upload(
                    run.addr,
                    &run.headers,
                    SDK_SECOND_UPLOAD as u64,
                    SDK_CUT_UPLOAD_SENT,
                )
                .await
                {
                    run.fail(error);
                }
                return;
            }
            run.upload(second_upload).await;
        });
    }
    workers.join_all().await;

    service.sdk_answers = run
        .answers
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    let errors = run
        .errors
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

#[then(regex = r"^every answer was one the SDK accepts$")]
fn every_answer_was_one_the_sdk_accepts(service: &mut Service) -> Outcome {
    if service.sdk_answers.is_empty() {
        return Err("the SDK got no answers".to_string());
    }
    let mut errors = Vec::new();
    for answer in &service.sdk_answers {
        let call = format!("{} {}", answer.method, answer.path);
        if answer.status == 401 || answer.status == 403 {
            errors.push(format!("{call}: the answer is {}", answer.status));
        } else if answer.path == "/health" || answer.path == "/api/files" {
            if !(200..=299).contains(&answer.status) {
                errors.push(format!("{call}: the answer is {}, want 2xx", answer.status));
            }
        } else if answer.path == "/upload" {
            if answer.status != 204 {
                errors.push(format!("{call}: the answer is {}, want 204", answer.status));
            }
        } else {
            if answer.status != 206 {
                errors.push(format!("{call}: the answer is {}, want 206", answer.status));
            }
            if answer.content_range.is_empty() {
                errors.push(format!("{call}: the answer has no Content-Range"));
            }
            let (start, end) = answer
                .asked_range
                .strip_prefix("bytes=")
                .and_then(|range| range.split_once('-'))
                .and_then(|(start, end)| {
                    Some((start.parse::<u64>().ok()?, end.parse::<u64>().ok()?))
                })
                .unwrap_or((0, 0));
            if !answer.cut && answer.read != end - start + 1 {
                errors.push(format!(
                    "{call}: read {} bytes of {}, want {}",
                    answer.read,
                    answer.asked_range,
                    end - start + 1
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn range_of(size: u64) -> String {
    let span = size.saturating_sub(SDK_CHUNK).max(1);
    let start = getrandom::u64().unwrap_or(0) % span;
    format!("bytes={start}-{}", start + SDK_CHUNK - 1)
}

impl SdkRun {
    async fn call(
        &self,
        method: &str,
        path: &str,
        extra: &[(&str, String)],
        body: Vec<u8>,
        cut_after: u64,
    ) -> Vec<u8> {
        let method_name = method;
        let Ok(method) = reqwest::Method::from_bytes(method.as_bytes()) else {
            self.fail(format!("{method_name} is not a method"));
            return Vec::new();
        };
        let mut request = self
            .client
            .request(method, format!("http://{}{path}", self.addr));
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        let mut asked_range = String::new();
        for (name, value) in extra {
            if name.eq_ignore_ascii_case("Range") {
                asked_range = value.clone();
            }
            request = request.header(*name, value);
        }
        if !body.is_empty() {
            request = request.body(body);
        }
        let mut response = match request.send().await {
            Ok(response) => response,
            Err(error) => {
                self.fail(format!("{method_name} {path}: {error}"));
                return Vec::new();
            }
        };
        let status = response.status().as_u16();
        let content_range = response
            .headers()
            .get("Content-Range")
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
            .unwrap_or_default();
        let mut answer = Vec::new();
        loop {
            if cut_after > 0 && answer.len() as u64 >= cut_after {
                answer.truncate(cut_after as usize);
                break;
            }
            match response.chunk().await {
                Ok(Some(chunk)) => answer.extend_from_slice(&chunk),
                Ok(None) => break,
                Err(error) => {
                    self.fail(format!(
                        "{method_name} {path} {asked_range} after {}: {error:?}",
                        answer.len()
                    ));
                    break;
                }
            }
        }
        drop(response);
        self.answers
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(SdkAnswer {
                method: method_name.to_string(),
                path: path.to_string(),
                asked_range,
                cut: cut_after > 0,
                status,
                content_range,
                read: answer.len() as u64,
            });
        answer
    }

    async fn files(&self) -> Result<HashMap<String, u64>, String> {
        let answer = self.call("GET", "/api/files", &[], Vec::new(), 0).await;
        let listing: Value = serde_json::from_slice(&answer).map_err(|error| {
            format!(
                "the answer is not a list of files: {error}: {}",
                String::from_utf8_lossy(&answer)
            )
        })?;
        let files = listing["files"].as_array().cloned().unwrap_or_default();
        if files.len() != 10 {
            return Err(format!(
                "the file list has {} files, want 10: {}",
                files.len(),
                String::from_utf8_lossy(&answer)
            ));
        }
        Ok(files
            .iter()
            .filter_map(|file| Some((file["name"].as_str()?.to_string(), file["size"].as_u64()?)))
            .collect())
    }

    async fn upload(&self, body: Vec<u8>) {
        let headers: Vec<(&str, String)> = SDK_UPLOAD_HEADERS
            .iter()
            .map(|(name, value)| (*name, value.to_string()))
            .collect();
        self.call("POST", "/upload", &headers, body, 0).await;
    }

    fn fail(&self, error: String) {
        self.errors
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(error);
    }
}
