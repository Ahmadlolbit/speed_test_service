use std::future::Future;
use std::sync::Arc;

use axum::Router;
use axum::extract::Request;
use hyper::body::Incoming;
use serde_json::Value;
use tower::ServiceExt;

use crate::answer;
use crate::config::{Config, Vars};
use crate::health;
use crate::log::Log;
use crate::measuring;
use crate::server;

#[derive(Clone, Debug)]
pub struct Context {
    pub config: Arc<Config>,
    pub log: Log,
}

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
    let context = Context {
        config: Arc::new(config),
        log: log.clone(),
    };
    let addr = &context.config.http_addr;

    let listener = server::bind(addr)
        .await
        .map_err(|error| format!("listen on {addr}: {error}"))?;

    log.info(
        "starting http server",
        &[("addr", Value::from(addr.to_string()))],
    );
    server::serve(
        listener,
        ServiceExt::<Request<Incoming>>::map_response(router(&context), answer::finish),
        server::Timeouts::from_config(&context.config),
        stop,
        log,
    )
    .await;
    log.info("http server stopped", &[]);

    Ok(())
}

fn router(context: &Context) -> Router {
    let open = Router::new().merge(health::routes());
    let protected = Router::new().merge(measuring::routes(context));
    open.merge(protected).fallback(answer::not_found)
}
