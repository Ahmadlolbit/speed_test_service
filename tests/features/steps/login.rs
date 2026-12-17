use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use cucumber::{given, when};

use crate::steps::sdk::send_as_the_sdk;
use crate::world::{Outcome, Service};

#[given(regex = r#"^the service runs with the username "([^"]*)" and the password "([^"]*)"$"#)]
async fn the_service_runs_with_the_credentials(
    service: &mut Service,
    username: String,
    password: String,
) -> Outcome {
    service.set("BASIC_AUTH_USERNAME", &username);
    service.set("BASIC_AUTH_PASSWORD", &password);
    service.runs().await
}

#[when(
    regex = r#"^(GET|HEAD|POST) (\S+) arrives with the username "([^"]*)" and the password "([^"]*)"$"#
)]
async fn arrives_with_the_credentials(
    service: &mut Service,
    method: String,
    path: String,
    username: String,
    password: String,
) -> Outcome {
    let headers = [basic(&username, &password)];
    service.send(&method, &path, &headers, Vec::new()).await
}

#[when(
    regex = r#"^(GET|POST) (\S+) arrives as the SDK sends it with the username "([^"]*)" and the password "([^"]*)"$"#
)]
async fn arrives_as_the_sdk_sends_it_with_the_credentials(
    service: &mut Service,
    method: String,
    path: String,
    username: String,
    password: String,
) -> Outcome {
    send_as_the_sdk(service, &method, &path, vec![basic(&username, &password)]).await
}

pub fn basic(username: &str, password: &str) -> (String, String) {
    (
        "Authorization".to_string(),
        format!(
            "Basic {}",
            STANDARD.encode(format!("{username}:{password}"))
        ),
    )
}
