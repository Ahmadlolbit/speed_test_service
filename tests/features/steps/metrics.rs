use std::net::{SocketAddr, TcpListener};
use std::time::{Duration, Instant};

use cucumber::{given, then, when};
use tokio::net::TcpStream;

use crate::world::{Outcome, Service};

const SOON_LIMIT: Duration = Duration::from_secs(5);

#[given(regex = r"^the service has a metrics port$")]
fn the_service_has_a_metrics_port(service: &mut Service) {
    service.open_metrics_port();
}

#[given(regex = r"^the metrics port is taken$")]
fn the_metrics_port_is_taken(service: &mut Service) -> Outcome {
    service.open_metrics_port();
    let listener = TcpListener::bind(metrics_addr(service)?).map_err(|error| error.to_string())?;
    service.held_port = Some(listener);
    Ok(())
}

#[when(regex = r"^([A-Z]+) (\S+) arrives on the metrics port$")]
async fn arrives_on_the_metrics_port(
    service: &mut Service,
    method: String,
    path: String,
) -> Outcome {
    let addr = metrics_addr(service)?;
    service.send_to(addr, &method, &path, &[], Vec::new()).await
}

#[then(regex = r#"^the metrics show "(.*)"$"#)]
async fn the_metrics_show(service: &mut Service, line: String) -> Outcome {
    let deadline = Instant::now() + SOON_LIMIT;
    loop {
        let text = scrape(service).await?;
        if text.lines().any(|got| got == line) {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!("the metrics do not show {line:?}: {text}"));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[then(regex = r#"^the metrics do not mention "(.*)"$"#)]
async fn the_metrics_do_not_mention(service: &mut Service, text: String) -> Outcome {
    let scraped = scrape(service).await?;
    if scraped.contains(&text) {
        Err(format!("the metrics mention {text:?}: {scraped}"))
    } else {
        Ok(())
    }
}

#[then(regex = r"^the metrics port takes no connection$")]
async fn the_metrics_port_takes_no_connection(service: &mut Service) -> Outcome {
    let addr = metrics_addr(service)?;
    match TcpStream::connect(addr).await {
        Ok(_) => Err(format!("a connection to {addr} was taken")),
        Err(_) => Ok(()),
    }
}

async fn scrape(service: &mut Service) -> Result<String, String> {
    let addr = metrics_addr(service)?;
    let answer = reqwest::Client::builder()
        .no_proxy()
        .timeout(SOON_LIMIT)
        .build()
        .map_err(|error| error.to_string())?
        .get(format!("http://{addr}/metrics"))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if answer.status().as_u16() != 200 {
        return Err(format!("the metrics port answered {}", answer.status()));
    }
    answer.text().await.map_err(|error| error.to_string())
}

fn metrics_addr(service: &Service) -> Result<SocketAddr, String> {
    service
        .metrics_addr
        .ok_or_else(|| "the service has no metrics port".to_string())
}
