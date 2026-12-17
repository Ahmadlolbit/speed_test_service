use std::time::{Duration, Instant};

use cucumber::{given, then, when};

use crate::world::Read;

use crate::world::{Outcome, Service, WAIT_LIMIT};

#[when(regex = r#"^(GET|HEAD|POST) (\S+) arrives with the range "([^"]*)"$"#)]
async fn arrives_with_the_range(
    service: &mut Service,
    method: String,
    path: String,
    range: String,
) -> Outcome {
    let headers = [("Range".to_string(), range)];
    service.send(&method, &path, &headers, Vec::new()).await
}

#[given(regex = r#"^a download of the range "([^"]*)" of (\S+) has read its first (\d+) bytes$"#)]
async fn a_download_has_read_its_first_bytes(
    service: &mut Service,
    range: String,
    file: String,
    first: u64,
) -> Outcome {
    let client = reqwest::Client::builder()
        .http1_only()
        .no_proxy()
        .timeout(WAIT_LIMIT)
        .build()
        .map_err(|error| error.to_string())?;
    let mut response = client
        .get(format!("http://{}/download/{file}", service.addr))
        .header("Range", range)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if response.status().as_u16() != 206 {
        return Err(format!("the answer is {}, want 206", response.status()));
    }
    let mut read = 0u64;
    while read < first {
        match response.chunk().await {
            Ok(Some(chunk)) => read += chunk.len() as u64,
            Ok(None) => return Err(format!("the download ended after {read} bytes")),
            Err(error) => return Err(error.to_string()),
        }
    }
    service.download = Some(tokio::spawn(async move {
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => read += chunk.len() as u64,
                Ok(None) => return Ok(read),
                Err(error) => {
                    return Err(format!("the download ended after {read} bytes: {error}"));
                }
            }
        }
    }));
    Ok(())
}

#[then(regex = r"^the download ends with all (\d+) bytes$")]
async fn the_download_ends_with_all_bytes(service: &mut Service, want: u64) -> Outcome {
    let download = service
        .download
        .take()
        .ok_or_else(|| "no download is running".to_string())?;
    let got = tokio::time::timeout(WAIT_LIMIT, download)
        .await
        .map_err(|_| "the download did not end".to_string())?
        .map_err(|error| error.to_string())??;
    if got == want {
        Ok(())
    } else {
        Err(format!("the download ended with {got} bytes, want {want}"))
    }
}

#[when(regex = r#"^a connection asks for the range "([^"]*)" of (\S+) and reads nothing$"#)]
async fn a_connection_asks_for_a_range_and_reads_nothing(
    service: &mut Service,
    range: String,
    file: String,
) -> Outcome {
    service.connect().await?;
    let request = format!(
        "GET /download/{file} HTTP/1.1\r\nHost: speedtest.example.com\r\nRange: {range}\r\n\r\n"
    );
    let connection = service.connection()?;
    connection.send(request.as_bytes()).await?;
    connection.head_arrived().await
}

#[when(regex = r#"^a connection with a small window asks for the range "([^"]*)" of (\S+)$"#)]
async fn a_connection_with_a_small_window_asks_for_a_range(
    service: &mut Service,
    range: String,
    file: String,
) -> Outcome {
    service.connect_with_small_window().await?;
    let request = format!(
        "GET /download/{file} HTTP/1.1\r\nHost: speedtest.example.com\r\nRange: {range}\r\n\r\n"
    );
    service.connection()?.send(request.as_bytes()).await
}

#[then(regex = r"^the connection reads (\d+) bytes a second for (\d+) seconds without being cut$")]
async fn the_connection_reads_slowly(
    service: &mut Service,
    per_second: usize,
    seconds: u64,
) -> Outcome {
    service
        .connection()?
        .read_slowly(per_second, Duration::from_secs(seconds))
        .await
}

#[then(
    regex = r"^after (\d+(?:\.\d+)?) seconds? the connection ends before (\d+) bytes have arrived$"
)]
async fn after_a_while_the_connection_ends_before(
    service: &mut Service,
    seconds: f64,
    limit: usize,
) -> Outcome {
    tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
    let connection = service.connection()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match connection
            .read_some(deadline.saturating_duration_since(Instant::now()))
            .await
        {
            Read::Bytes if connection.received() >= limit => {
                return Err(format!("{} bytes arrived", connection.received()));
            }
            Read::Bytes => {}
            Read::Closed => return Ok(()),
            Read::TimedOut => {
                return Err(format!(
                    "the connection is still open after {} bytes",
                    connection.received()
                ));
            }
        }
    }
}
