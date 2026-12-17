use std::future::Future;

use axum::Router;
use axum::extract::Request;
use hyper::body::Incoming;
use serde_json::Value;
use tower::ServiceExt;

use crate::answer;
use crate::config::{Config, Vars};
use crate::health;
use crate::log::Log;
use crate::server;

pub async fn run(vars: Vars, log: Log, stop: impl Future<Output = ()> + Send) -> u8 {
    match serve(vars, &log, stop).await {
        Ok(()) => 0,
        Err(error) => {
            log.error("exiting", &[("error", Value::from(error))]);
            1
        }
    }
}

async fn serve(vars: Vars, log: &Log, stop: impl Future<Output = ()> + Send) -> Result<(), String> {
    let config = Config::load(&vars).map_err(|invalid| format!("load config: {invalid}"))?;
    log.configure(config.log_level, config.log_format);

    let listener = server::bind(&config.http_addr)
        .await
        .map_err(|error| format!("listen on {}: {error}", config.http_addr))?;

    log.info(
        "starting http server",
        &[("addr", Value::from(config.http_addr.to_string()))],
    );
    server::serve(
        listener,
        ServiceExt::<Request<Incoming>>::map_response(router(), answer::finish),
        server::Timeouts::from_config(&config),
        stop,
        log,
    )
    .await;
    log.info("http server stopped", &[]);

    Ok(())
}

fn router() -> Router {
    Router::new()
        .merge(health::routes())
        .fallback(answer::not_found)
}
