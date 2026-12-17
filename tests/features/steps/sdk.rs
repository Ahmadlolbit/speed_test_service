use cucumber::when;

use crate::world::{Outcome, Service};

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
