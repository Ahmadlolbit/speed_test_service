use std::future::Future;
use std::sync::Arc;

use axum::Router;
use axum::extract::Request;
use hyper::body::Incoming;
use serde_json::Value;
use tower::ServiceExt;

use crate::access::dev::DevTokens;
use crate::access::{self, Access};
use crate::answer;
use crate::call;
use crate::config::{Config, Vars};
use crate::health;
use crate::info;
use crate::log::Log;
use crate::measuring;
use crate::results;
use crate::results::store::{self, Store};
use crate::server;

#[derive(Clone, Debug)]
pub struct Context {
    pub config: Arc<Config>,
    pub log: Log,
    pub store: Option<Store>,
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
    let store = match &config.database_url {
        Some(url) => Some(Store::open(url).await?),
        None => {
            log.info("results are not stored: DATABASE_URL is not set", &[]);
            None
        }
    };
    let context = Context {
        config: Arc::new(config),
        log: log.clone(),
        store,
    };
    let addr = &context.config.http_addr;
    let service = ServiceExt::<Request<Incoming>>::map_response(router(&context), answer::finish);

    let listener = server::bind(addr)
        .await
        .map_err(|error| format!("listen on {addr}: {error}"))?;
    let retention = match (&context.store, context.config.results_retention_days) {
        (Some(store), Some(days)) => Some(tokio::spawn(results::retention::keep(
            store.clone(),
            days,
            log.clone(),
        ))),
        _ => None,
    };

    log.info(
        "starting http server",
        &[("addr", Value::from(addr.to_string()))],
    );
    server::serve(
        listener,
        service,
        server::Timeouts::from_config(&context.config),
        stop,
        log,
    )
    .await;
    log.info("http server stopped", &[]);
    if let Some(retention) = retention {
        retention.abort();
    }
    if let Some(store) = &context.store {
        store.close().await;
    }

    Ok(())
}

pub async fn migrate(vars: Vars, log: Log) -> u8 {
    let url = match Config::load_database_url(&vars) {
        Ok(Some(url)) => url,
        Ok(None) => {
            log.error(
                "exiting",
                &[("error", Value::from("DATABASE_URL: must be set to migrate"))],
            );
            return 1;
        }
        Err(invalid) => {
            log.error(
                "exiting",
                &[("error", Value::from(format!("load config: {invalid}")))],
            );
            return 1;
        }
    };
    match store::migrate(&url).await {
        Ok(version) => {
            log.info(
                "migrated",
                &[
                    ("table", Value::from(store::TABLE)),
                    ("version", Value::from(version)),
                ],
            );
            0
        }
        Err(error) => {
            log.error("exiting", &[("error", Value::from(error))]);
            1
        }
    }
}

fn router(context: &Context) -> Router {
    let dev = DevTokens::from_context(context);
    let mut open = Router::new().merge(health::routes());
    if let Some(dev) = &dev {
        let mut route = access::dev::routes(dev.clone());
        if let Some(login) = Access::login_only(context) {
            route = route.route_layer(axum::middleware::from_fn_with_state(login, access::guard));
        }
        open = open.merge(called(context, route));
    }
    let protected = Router::new()
        .merge(measuring::routes(context))
        .merge(info::routes(context))
        .merge(results::routes(context))
        .route_layer(axum::middleware::from_fn_with_state(
            Access::from_context(context, dev.as_ref()),
            access::guard,
        ));
    open.merge(called(context, protected))
        .fallback(answer::not_found)
}

fn called(context: &Context, routes: Router) -> Router {
    routes
        .route_layer(axum::middleware::from_fn_with_state(
            context.log.clone(),
            call::record,
        ))
        .method_not_allowed_fallback(answer::method_not_allowed)
}
