use std::time::{Duration, Instant};

use cucumber::then;
use serde_json::Value;

use crate::world::{Outcome, Service};

const SOON_LIMIT: Duration = Duration::from_secs(5);
const SETTLE_TIME: Duration = Duration::from_millis(300);

#[then(regex = r"^the log has (\d+) call lines?$")]
async fn the_log_has_call_lines(service: &mut Service, want: usize) -> Outcome {
    wait_for_calls(service, want, |_| true, "").await
}

#[then(regex = r"^the log has (\d+) call lines? for (GET|HEAD|POST) (\S+) with status (\d+)$")]
async fn the_log_has_call_lines_for(
    service: &mut Service,
    want: usize,
    method: String,
    path: String,
    status: u16,
) -> Outcome {
    wait_for_calls(
        service,
        want,
        |line| {
            line["method"] == method.as_str()
                && line["path"] == path.as_str()
                && line["status"] == status
        },
        &format!(" for {method} {path} with status {status}"),
    )
    .await
}

#[then(regex = r"^the call line for (GET|HEAD|POST) (\S+) says (\d+) bytes$")]
fn the_call_line_says_bytes(
    service: &mut Service,
    method: String,
    path: String,
    want: u64,
) -> Outcome {
    let lines = call_lines(service);
    let line = lines
        .iter()
        .find(|line| line["method"] == method.as_str() && line["path"] == path.as_str())
        .ok_or_else(|| format!("the log has no call line for {method} {path}"))?;
    if line["bytes"] == want {
        Ok(())
    } else {
        Err(format!(
            "the call line says {} bytes, want {want}",
            line["bytes"]
        ))
    }
}

pub fn call_lines(service: &Service) -> Vec<Value> {
    service
        .log
        .lines()
        .into_iter()
        .filter(|line| line["msg"] == "call")
        .collect()
}

async fn wait_for_calls(
    service: &Service,
    want: usize,
    matches: impl Fn(&Value) -> bool,
    what: &str,
) -> Outcome {
    let deadline = Instant::now() + SOON_LIMIT;
    loop {
        let got = call_lines(service)
            .iter()
            .filter(|line| matches(line))
            .count();
        if got == want {
            tokio::time::sleep(SETTLE_TIME).await;
            let settled = call_lines(service)
                .iter()
                .filter(|line| matches(line))
                .count();
            if settled == want {
                return Ok(());
            }
            return Err(format!(
                "the log has {settled} call lines{what} after a moment, want {want}: {}",
                service.log.text()
            ));
        }
        if Instant::now() > deadline {
            return Err(format!(
                "the log has {got} call lines{what}, want {want}: {}",
                service.log.text()
            ));
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
