use cucumber::gherkin::Step;
use cucumber::{then, when};
use serde_json::Value;

use crate::world::{Outcome, Service};

const GOOD_RESULT: &str = r#"{"ping_ms":23.4,"download_mbps":48.21,"upload_mbps":11.07,"pad":""}"#;

#[when(regex = r"^POST (\S+) arrives with the body:$")]
async fn arrives_with_the_body(
    service: &mut Service,
    path: String,
    #[step] step: &Step,
) -> Outcome {
    let body = docstring(step)?;
    service.send("POST", &path, &[], body.into_bytes()).await
}

#[when(regex = r#"^POST (\S+) arrives with the header "([^:]+): (.*)" and the body:$"#)]
async fn arrives_with_the_header_and_the_body(
    service: &mut Service,
    path: String,
    name: String,
    value: String,
    #[step] step: &Step,
) -> Outcome {
    let body = docstring(step)?;
    service
        .send("POST", &path, &[(name, value)], body.into_bytes())
        .await
}

#[when(regex = r"^POST (\S+) arrives with a good result padded to (\d+) bytes$")]
async fn arrives_with_a_padded_result(service: &mut Service, path: String, size: usize) -> Outcome {
    let padding = size
        .checked_sub(GOOD_RESULT.len())
        .ok_or_else(|| format!("a good result has more than {size} bytes"))?;
    let body = GOOD_RESULT.replace(
        r#""pad":"""#,
        &format!(r#""pad":"{}""#, "x".repeat(padding)),
    );
    service.send("POST", &path, &[], body.into_bytes()).await
}

#[then(regex = r#"^the error message is "(.*)"$"#)]
fn the_error_message_is(service: &mut Service, want: String) -> Outcome {
    let body = &service.answer()?.body;
    let answer: Value = serde_json::from_slice(body).map_err(|_| {
        format!(
            "the answer is not an error body: {}",
            String::from_utf8_lossy(body)
        )
    })?;
    match answer["error"]["message"].as_str() {
        Some(got) if got == want => Ok(()),
        got => Err(format!("the error message is {got:?}, want {want:?}")),
    }
}

#[then(regex = r#"^the log has a line "(.*)" at level (DEBUG|INFO|WARN|ERROR) with:$"#)]
fn the_log_has_a_line_with(
    service: &mut Service,
    msg: String,
    level: String,
    #[step] step: &Step,
) -> Outcome {
    let table = step
        .table
        .as_ref()
        .ok_or_else(|| "the step has no table".to_string())?;
    let mut want = Vec::new();
    for row in table.rows.iter().skip(1) {
        let value: Value = serde_json::from_str(&row[1])
            .map_err(|error| format!("{} is not JSON: {error}", row[1]))?;
        want.push((row[0].clone(), value));
    }
    let lines = service.log.lines();
    let found = lines.iter().any(|line| {
        line["msg"] == msg.as_str()
            && line["level"] == level.as_str()
            && want.iter().all(|(field, value)| {
                line.as_object()
                    .and_then(|line| line.get(field))
                    .is_some_and(|got| got == value)
            })
    });
    if found {
        Ok(())
    } else {
        Err(format!(
            "the log has no line {msg:?} at level {level} with {want:?}: {}",
            service.log.text()
        ))
    }
}

#[then(regex = r#"^the log has no line "(.*)"$"#)]
fn the_log_has_no_line(service: &mut Service, msg: String) -> Outcome {
    match service
        .log
        .lines()
        .into_iter()
        .find(|line| line["msg"] == msg.as_str())
    {
        Some(line) => Err(format!("the log has a line {msg:?}: {line}")),
        None => Ok(()),
    }
}

#[then(regex = r#"^the error code on the connection is "(.*)"$"#)]
fn the_error_code_on_the_connection_is(service: &mut Service, want: String) -> Outcome {
    let answer = service
        .connection()?
        .last
        .as_ref()
        .ok_or_else(|| "no answer arrived on the connection".to_string())?;
    let body: Value = serde_json::from_slice(&answer.body).map_err(|_| {
        format!(
            "the answer is not an error body: {}",
            String::from_utf8_lossy(&answer.body)
        )
    })?;
    match body["error"]["code"].as_str() {
        Some(got) if got == want => Ok(()),
        got => Err(format!("the error code is {got:?}, want {want:?}")),
    }
}

fn docstring(step: &Step) -> Result<String, String> {
    step.docstring
        .clone()
        .map(|text| text.trim().to_string())
        .ok_or_else(|| "the step has no text".to_string())
}
