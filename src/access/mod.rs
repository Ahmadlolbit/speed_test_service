pub mod login;

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use serde_json::Value;

use crate::answer;
use crate::app::Context;
use crate::call::short_path;
use crate::log::Log;

use self::login::Login;

#[derive(Clone, Debug)]
pub struct Access(Arc<Doors>);

#[derive(Debug)]
struct Doors {
    login: Option<Login>,
    log: Log,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Missing,
    Malformed,
    Login,
}

impl Refusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Refusal::Missing => "missing",
            Refusal::Malformed => "malformed",
            Refusal::Login => "login",
        }
    }
}

impl Access {
    pub fn from_context(context: &Context) -> Access {
        let login = context.config.basic_auth.as_ref().map(Login::new);
        if login.is_none() {
            context.log.warn(
                "access is open: no token key, no dev token route and no login are set, so anyone who reaches the server may use it",
                &[],
            );
        }
        Access(Arc::new(Doors {
            login,
            log: context.log.clone(),
        }))
    }

    fn check(&self, headers: &HeaderMap) -> Result<(), Refusal> {
        let Some(login) = &self.0.login else {
            return Ok(());
        };
        let Some(authorization) = headers.get(header::AUTHORIZATION) else {
            return Err(Refusal::Missing);
        };
        let (username, password) = login::credentials(authorization).ok_or(Refusal::Malformed)?;
        if login.matches(&username, &password) {
            Ok(())
        } else {
            Err(Refusal::Login)
        }
    }

    fn refuse(&self, refusal: Refusal, request: &Request) -> Response {
        self.0.log.info(
            "unauthorized",
            &[
                ("method", Value::from(request.method().as_str())),
                ("path", Value::from(short_path(request.uri().path()))),
                ("reason", Value::from(refusal.as_str())),
            ],
        );
        let mut response = answer::error(
            StatusCode::UNAUTHORIZED,
            "unauthenticated",
            "The username or password is missing or wrong.",
        );
        response.headers_mut().append(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"Speed Test\""),
        );
        response
    }
}

pub async fn guard(State(access): State<Access>, request: Request, next: Next) -> Response {
    match access.check(request.headers()) {
        Ok(()) => next.run(request).await,
        Err(refusal) => access.refuse(refusal, &request),
    }
}
