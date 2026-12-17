use std::net::{SocketAddr, TcpListener};

use cucumber::{given, then};
use serde_json::Value;

use crate::world::{Outcome, Service};

#[then(regex = r#"^the client's address is "(.*)"$"#)]
fn the_clients_address_is(service: &mut Service, want: String) -> Outcome {
    let body = &service.answer()?.body;
    let info: Value = serde_json::from_slice(body).map_err(|error| {
        format!(
            "the answer is not JSON: {error}: {}",
            String::from_utf8_lossy(body)
        )
    })?;
    match info["ip"].as_str() {
        Some(got) if got == want => Ok(()),
        got => Err(format!("the client's address is {got:?}, want {want:?}")),
    }
}

#[given(regex = r"^the service listens on every address of its port$")]
fn the_service_listens_on_every_address(service: &mut Service) -> Outcome {
    let port = (0..1000)
        .map(|_| 20_000 + u16::from_le_bytes([random_byte(), random_byte()]) % 10_000)
        .find(|port| {
            TcpListener::bind(("::", *port)).is_ok()
                && TcpListener::bind(("127.0.0.1", *port)).is_ok()
        })
        .ok_or_else(|| "no free port below the ephemeral range".to_string())?;
    service.addr = SocketAddr::from(([127, 0, 0, 1], port));
    service.set("HTTP_ADDR", &format!(":{port}"));
    Ok(())
}

fn random_byte() -> u8 {
    uuid::Uuid::new_v4().as_bytes()[0]
}

#[then(regex = r#"^the server's (location|description) is "(.*)"$"#)]
fn the_servers_text_is(service: &mut Service, key: String, want: String) -> Outcome {
    let body = &service.answer()?.body;
    let info: Value = serde_json::from_slice(body).map_err(|error| {
        format!(
            "the answer is not JSON: {error}: {}",
            String::from_utf8_lossy(body)
        )
    })?;
    match info["server"][key.as_str()].as_str() {
        Some(got) if got == want => Ok(()),
        got => Err(format!("the server's {key} is {got:?}, want {want:?}")),
    }
}
