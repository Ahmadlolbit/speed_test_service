use axum::http::HeaderValue;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use subtle::ConstantTimeEq;

use crate::config::{BasicAuth, Secret};

#[derive(Clone, Debug)]
pub struct Login {
    username: String,
    password: Secret,
}

impl Login {
    pub fn new(basic_auth: &BasicAuth) -> Login {
        Login {
            username: basic_auth.username.clone(),
            password: basic_auth.password.clone(),
        }
    }

    pub fn matches(&self, username: &str, password: &str) -> bool {
        let username_matches = username.as_bytes().ct_eq(self.username.as_bytes());
        let password_matches = password.as_bytes().ct_eq(self.password.expose().as_bytes());
        bool::from(username_matches & password_matches)
    }
}

pub fn credentials(authorization: &HeaderValue) -> Option<(String, String)> {
    let encoded = basic_part(authorization)?;
    let decoded = STANDARD.decode(encoded).ok()?;
    let decoded = String::from_utf8(decoded).ok()?;
    let (username, password) = decoded.split_once(':')?;
    Some((username.to_string(), password.to_string()))
}

pub fn is_basic(authorization: &HeaderValue) -> bool {
    basic_part(authorization).is_some()
}

fn basic_part(authorization: &HeaderValue) -> Option<&str> {
    let authorization = authorization.to_str().ok()?;
    let prefix = authorization.get(..6)?;
    prefix
        .eq_ignore_ascii_case("Basic ")
        .then(|| &authorization[6..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(text: &str) -> HeaderValue {
        HeaderValue::from_str(text).unwrap()
    }

    fn login() -> Login {
        Login::new(&BasicAuth {
            username: "user".to_string(),
            password: Secret::new("pass"),
        })
    }

    #[test]
    fn credentials_are_read_as_go_reads_them() {
        assert_eq!(
            credentials(&header("Basic dXNlcjpwYXNz")),
            Some(("user".to_string(), "pass".to_string()))
        );
        assert_eq!(
            credentials(&header("basic dXNlcjpwYXNz")),
            Some(("user".to_string(), "pass".to_string()))
        );
        assert_eq!(
            credentials(&header("Basic dXNlcjpwOmFzcw==")),
            Some(("user".to_string(), "p:ass".to_string()))
        );
    }

    #[test]
    fn a_broken_header_has_no_credentials() {
        for text in [
            "Basic",
            "Basic dXNlcnBhc3M=",
            "Basic !!!",
            "Bearer dXNlcjpwYXNz",
            "Basicx dXNlcjpwYXNz",
        ] {
            assert_eq!(credentials(&header(text)), None, "{text}");
        }
    }

    #[test]
    fn only_both_right_values_match() {
        let login = login();
        assert!(login.matches("user", "pass"));
        assert!(!login.matches("user", "wrong"));
        assert!(!login.matches("wrong", "pass"));
        assert!(!login.matches("", ""));
        assert!(!login.matches("user", "pass "));
    }
}
