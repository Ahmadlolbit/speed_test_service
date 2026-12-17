use std::time::Duration;

use cucumber::{then, when};
use tokio::net::TcpStream;

use crate::world::{Outcome, Service};

#[when(regex = r#"^a connection sends "(.*)"$"#)]
async fn a_connection_sends(service: &mut Service, text: String) -> Outcome {
    service.connect().await?;
    service.connection()?.send(unescape(&text).as_bytes()).await
}

#[when(regex = r#"^the connection sends "(.*)"$"#)]
async fn the_connection_sends(service: &mut Service, text: String) -> Outcome {
    service.connection()?.send(unescape(&text).as_bytes()).await
}

#[when(regex = r"^the client closes the connection$")]
fn the_client_closes_the_connection(service: &mut Service) -> Outcome {
    service
        .connection
        .take()
        .map(drop)
        .ok_or_else(|| "no connection is open".to_string())
}

#[then(regex = r"^the connection gets an answer with status (\d+)$")]
async fn the_connection_gets_an_answer(service: &mut Service, status: u16) -> Outcome {
    let connection = service.connection()?;
    connection.read_answer().await?;
    match &connection.last {
        Some(answer) if answer.status == status => Ok(()),
        Some(answer) => Err(format!(
            "the answer is {}, want {status}: {}",
            answer.status, answer.head
        )),
        None => Err("no answer arrived".to_string()),
    }
}

#[then(regex = r#"^the answer on the connection has the line "(.*)"$"#)]
fn the_answer_on_the_connection_has_the_line(service: &mut Service, line: String) -> Outcome {
    let answer = service
        .connection()?
        .last
        .as_ref()
        .ok_or_else(|| "no answer arrived on the connection".to_string())?;
    if answer.head.lines().any(|got| got == line) {
        Ok(())
    } else {
        Err(format!("the answer has no line {line:?}: {}", answer.head))
    }
}

fn unescape(text: &str) -> String {
    text.replace("\\r", "\r").replace("\\n", "\n")
}

#[then(regex = r#"^the body on the connection is "(.*)"$"#)]
fn the_body_on_the_connection_is(service: &mut Service, body: String) -> Outcome {
    let answer = service
        .connection()?
        .last
        .as_ref()
        .ok_or_else(|| "no answer arrived on the connection".to_string())?;
    if answer.body == body.as_bytes() {
        Ok(())
    } else {
        Err(format!(
            "the body is {:?}, want {body:?}",
            String::from_utf8_lossy(&answer.body)
        ))
    }
}

#[then(regex = r#"^the body on the connection is the line "(.*)"$"#)]
fn the_body_on_the_connection_is_the_line(service: &mut Service, line: String) -> Outcome {
    the_body_on_the_connection_is(service, format!("{line}\n"))
}

#[then(regex = r"^the connection is closed within (\d+(?:\.\d+)?) seconds?$")]
async fn the_connection_is_closed_within(service: &mut Service, seconds: f64) -> Outcome {
    service
        .connection()?
        .closed_within(Duration::from_secs_f64(seconds))
        .await
}

#[then(regex = r"^the connection is still open after (\d+(?:\.\d+)?) seconds?$")]
async fn the_connection_is_still_open_after(service: &mut Service, seconds: f64) -> Outcome {
    service
        .connection()?
        .open_after(Duration::from_secs_f64(seconds))
        .await
}

#[then(regex = r"^a new connection is refused$")]
async fn a_new_connection_is_refused(service: &mut Service) -> Outcome {
    match TcpStream::connect(service.addr).await {
        Ok(_) => Err(format!("a connection to {} was taken", service.addr)),
        Err(_) => Ok(()),
    }
}
