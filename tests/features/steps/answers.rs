use cucumber::gherkin::Step;
use cucumber::{then, when};
use serde_json::Value;

use crate::world::{Outcome, Service};

#[when(regex = r"^([A-Z]+) (\S+) arrives$")]
async fn arrives(service: &mut Service, method: String, path: String) -> Outcome {
    service.send(&method, &path, &[], Vec::new()).await
}

#[when(regex = r"^([A-Z]+) (\S+) arrives with the headers:$")]
async fn arrives_with_the_headers(
    service: &mut Service,
    method: String,
    path: String,
    #[step] step: &Step,
) -> Outcome {
    let table = step
        .table
        .as_ref()
        .ok_or_else(|| "the step has no table".to_string())?;
    let headers: Vec<(String, String)> = table
        .rows
        .iter()
        .skip(1)
        .map(|row| (row[0].clone(), row[1].clone()))
        .collect();
    service.send(&method, &path, &headers, Vec::new()).await
}

#[then(regex = r"^the answer is (\d+)$")]
fn the_answer_is(service: &mut Service, status: u16) -> Outcome {
    let answer = service.answer()?;
    if answer.status == status {
        Ok(())
    } else {
        Err(format!("the answer is {}, want {status}", answer.status))
    }
}

#[then(regex = r#"^the header (\S+) is "(.*)"$"#)]
fn the_header_is(service: &mut Service, name: String, value: String) -> Outcome {
    let answer = service.answer()?;
    let Some(got) = answer.headers.get(&name) else {
        return Err(format!("the answer has no header {name}, want {value:?}"));
    };
    let got = String::from_utf8_lossy(got.as_bytes()).into_owned();
    if got == value {
        Ok(())
    } else {
        Err(format!("the header {name} is {got:?}, want {value:?}"))
    }
}

#[then(regex = r"^the answer has no header (\S+)$")]
fn the_answer_has_no_header(service: &mut Service, name: String) -> Outcome {
    let values: Vec<_> = service.answer()?.headers.get_all(&name).iter().collect();
    if values.is_empty() {
        Ok(())
    } else {
        Err(format!("the header {name} is {values:?}, want none"))
    }
}

#[then(regex = r#"^the body is "([^"]*)"$"#)]
fn the_body_is(service: &mut Service, body: String) -> Outcome {
    body_is(service, body.as_bytes())
}

#[then(regex = r#"^the body is the line "(.*)"$"#)]
fn the_body_is_the_line(service: &mut Service, line: String) -> Outcome {
    body_is(service, format!("{line}\n").as_bytes())
}

#[then(regex = r"^the body is empty$")]
fn the_body_is_empty(service: &mut Service) -> Outcome {
    body_is(service, b"")
}

#[then(regex = r"^the body has (\d+) bytes$")]
fn the_body_has_bytes(service: &mut Service, want: usize) -> Outcome {
    let got = service.answer()?.body.len();
    if got == want {
        Ok(())
    } else {
        Err(format!("the body has {got} bytes, want {want}"))
    }
}

#[then(regex = r#"^the error code is "([^"]*)"$"#)]
fn the_error_code_is(service: &mut Service, code: String) -> Outcome {
    let body = &service.answer()?.body;
    let answer: Value = serde_json::from_slice(body).map_err(|_| {
        format!(
            "the answer is not an error body: {}",
            String::from_utf8_lossy(body)
        )
    })?;
    match answer["error"]["code"].as_str() {
        Some(got) if got == code => Ok(()),
        got => Err(format!(
            "the error code is {got:?}, want {code:?}: {}",
            String::from_utf8_lossy(body)
        )),
    }
}

fn body_is(service: &Service, want: &[u8]) -> Outcome {
    let body = &service.answer()?.body;
    if body.as_slice() == want {
        Ok(())
    } else {
        Err(format!(
            "the body is {:?}, want {:?}",
            String::from_utf8_lossy(body),
            String::from_utf8_lossy(want)
        ))
    }
}
