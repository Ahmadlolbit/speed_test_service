use std::net::SocketAddr;

use cucumber::when;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::steps::sdk::{SDK_UPLOAD_HEADERS, random_bytes};
use crate::world::{Outcome, Service};

const ANSWER_WAIT: Duration = Duration::from_millis(200);

#[when(regex = r"^POST /upload arrives with (\d+) random bytes( and the SDK's headers)?$")]
async fn upload_arrives_with_random_bytes(
    service: &mut Service,
    size: usize,
    sdk_headers: String,
) -> Outcome {
    let headers: Vec<(String, String)> = if sdk_headers.is_empty() {
        Vec::new()
    } else {
        SDK_UPLOAD_HEADERS
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    };
    service
        .send("POST", "/upload", &headers, random_bytes(size))
        .await
}

#[when(regex = r"^an upload of (\d+) bytes is cut by the client after (\d+) bytes$")]
async fn an_upload_is_cut_by_the_client(service: &mut Service, size: u64, after: usize) -> Outcome {
    cut_upload(service.addr, &[], size, after).await
}

pub async fn cut_upload(
    addr: SocketAddr,
    headers: &[(String, String)],
    size: u64,
    after: usize,
) -> Outcome {
    let mut stream = TcpStream::connect(addr)
        .await
        .map_err(|error| format!("cannot connect to {addr}: {error}"))?;
    let mut head = format!(
        "POST /upload HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {size}\r\nContent-Type: application/octet-stream\r\nX-Speedcheck-Light: 1\r\n"
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream
        .write_all(head.as_bytes())
        .await
        .map_err(|error| format!("cannot send: {error}"))?;
    stream
        .write_all(&random_bytes(after))
        .await
        .map_err(|error| format!("cannot send: {error}"))?;
    let mut answer = [0u8; 64];
    if let Ok(Ok(read)) = tokio::time::timeout(ANSWER_WAIT, stream.read(&mut answer)).await
        && read > 0
    {
        return Err(format!(
            "the upload was not cut: an answer came back: {:?}",
            String::from_utf8_lossy(&answer[..read])
        ));
    }
    drop(stream);
    Ok(())
}
