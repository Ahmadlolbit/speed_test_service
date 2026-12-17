#![forbid(unsafe_code)]

use std::process::ExitCode;

use speed_test_service::log::Log;
use speed_test_service::{app, config};

#[tokio::main]
async fn main() -> ExitCode {
    let vars = config::vars_from_os(std::env::vars_os());
    let log = Log::new(std::io::stdout());
    ExitCode::from(app::run(vars, log, stop_signal()).await)
}

async fn stop_signal() {
    let interrupt = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut terminate) => {
                terminate.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
}
