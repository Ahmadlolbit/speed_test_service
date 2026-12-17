use std::time::Duration;

use cucumber::{given, then, when};

use crate::world::{Outcome, Service};

#[given(regex = r"^the service runs$")]
async fn the_service_runs(service: &mut Service) -> Outcome {
    service.runs().await
}

#[given(regex = r#"^the setting (\w+) is "(.*)"$"#)]
fn the_setting_is(service: &mut Service, key: String, value: String) {
    service.set(&key, &value);
}

#[given(regex = r#"^(\w+) is set to "([^"]*)"$"#)]
fn is_set_to(service: &mut Service, key: String, value: String) {
    service.set(&key, &value);
    service.bad_keys.push(key);
}

#[given(regex = r"^the port of the service is taken$")]
fn the_port_is_taken(service: &mut Service) -> Outcome {
    service.hold_port()
}

#[when(regex = r"^the service starts$")]
fn the_service_starts(service: &mut Service) {
    service.start();
}

#[when(regex = r"^it is told to stop$")]
async fn it_is_told_to_stop(service: &mut Service) -> Outcome {
    service.stop().await
}

#[then(regex = r"^it stops$")]
async fn it_stops(service: &mut Service) -> Outcome {
    service.wait_for_exit(false).await
}

#[then(regex = r"^it stops and names every bad value$")]
async fn it_stops_and_names_every_bad_value(service: &mut Service) -> Outcome {
    service.wait_for_exit(true).await?;
    if service.exit_code == Some(0) {
        return Err("the service exited with code 0, want a non-zero code".to_string());
    }
    let text = service.log.text();
    let exiting: Vec<&str> = text
        .lines()
        .filter(|line| line.contains(r#""msg":"exiting""#))
        .collect();
    if exiting.len() != 1 {
        return Err(format!(
            "the log has {} exiting lines, want 1: {text}",
            exiting.len()
        ));
    }
    for key in &service.bad_keys {
        if !exiting[0].contains(key.as_str()) {
            return Err(format!(
                "the exiting line does not name {key}: {}",
                exiting[0]
            ));
        }
    }
    Ok(())
}

#[then(regex = r"^it ends with exit code (\d+)$")]
async fn it_ends_with_exit_code(service: &mut Service, code: u8) -> Outcome {
    service.wait_for_exit(false).await?;
    if service.exit_code != Some(code) {
        return Err(format!(
            "the service ended with code {:?}, want {code}: {}",
            service.exit_code,
            service.log.text()
        ));
    }
    Ok(())
}

#[then(regex = r#"^the "(\w+)" line names a path of (\d+) bytes$"#)]
fn the_line_names_a_path_of(service: &mut Service, message: String, want: usize) -> Outcome {
    let lines = service.log.lines();
    let line = lines
        .iter()
        .find(|line| line["msg"] == message.as_str())
        .ok_or_else(|| format!("the log has no {message:?} line"))?;
    let got = line["path"].as_str().map_or(0, str::len);
    if got == want {
        Ok(())
    } else {
        Err(format!(
            "the {message:?} line names a path of {got} bytes, want {want}"
        ))
    }
}

#[then(regex = r#"^the log says "(.*)"$"#)]
fn the_log_says(service: &mut Service, text: String) -> Outcome {
    let log = service.log.text();
    if log.contains(&text) {
        Ok(())
    } else {
        Err(format!("the log does not say {text:?}: {log}"))
    }
}

#[then(regex = r#"^the log does not say "(.*)"$"#)]
fn the_log_does_not_say(service: &mut Service, text: String) -> Outcome {
    let log = service.log.text();
    if log.contains(&text) {
        Err(format!("the log says {text:?}: {log}"))
    } else {
        Ok(())
    }
}

#[then(regex = r"^the log has no line at level ERROR$")]
fn the_log_has_no_error_line(service: &mut Service) -> Outcome {
    match service
        .log
        .text()
        .lines()
        .find(|line| line.contains(r#""level":"ERROR""#))
    {
        Some(line) => Err(format!("the log has a line at level ERROR: {line}")),
        None => Ok(()),
    }
}

#[then(regex = r#"^the log has a line "(.*)" at level (DEBUG|INFO|WARN|ERROR)$"#)]
fn the_log_has_a_line_at_level(service: &mut Service, msg: String, level: String) -> Outcome {
    let found = service
        .log
        .lines()
        .iter()
        .any(|line| line["msg"] == msg.as_str() && line["level"] == level.as_str());
    if found {
        Ok(())
    } else {
        Err(format!(
            "the log has no line {msg:?} at level {level}: {}",
            service.log.text()
        ))
    }
}

#[then(regex = r"^it stopped within (\d+(?:\.\d+)?) seconds?$")]
fn it_stopped_within(service: &mut Service, seconds: f64) -> Outcome {
    match service.stopped_in {
        Some(took) if took <= Duration::from_secs_f64(seconds) => Ok(()),
        Some(took) => Err(format!(
            "the stop took {took:?}, want at most {seconds} seconds"
        )),
        None => Err("the service was not told to stop".to_string()),
    }
}
