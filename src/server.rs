use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use axum::response::Response;
use hyper::Request;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinError, JoinSet};
use tower::{Service, ServiceExt};

use crate::config::ListenAddr;
use crate::log::Log;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer(pub SocketAddr);

pub async fn bind(addr: &ListenAddr) -> io::Result<TcpListener> {
    listen(addr).await.map_err(|error| {
        if error.kind() == io::ErrorKind::AddrInUse {
            io::Error::new(io::ErrorKind::AddrInUse, "address already in use")
        } else {
            error
        }
    })
}

async fn listen(addr: &ListenAddr) -> io::Result<TcpListener> {
    if !addr.host.is_empty() {
        return TcpListener::bind((addr.host.as_str(), addr.port)).await;
    }
    match TcpListener::bind((Ipv6Addr::UNSPECIFIED, addr.port)).await {
        Ok(listener) => Ok(listener),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
            ) =>
        {
            Err(error)
        }
        Err(_) => TcpListener::bind((Ipv4Addr::UNSPECIFIED, addr.port)).await,
    }
}

pub async fn serve<S>(listener: TcpListener, service: S, stop: impl Future<Output = ()>, log: &Log)
where
    S: Service<Request<Incoming>, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send,
{
    let mut stop = std::pin::pin!(stop);
    let mut connections = JoinSet::new();

    loop {
        tokio::select! {
            () = &mut stop => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    connections.spawn(serve_connection(stream, peer, service.clone(), log.clone()));
                }
                Err(error) => {
                    log.warn("accept failed", &[("error", Value::from(error.to_string()))]);
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
            Some(joined) = connections.join_next(), if !connections.is_empty() => {
                report_panic(joined, log);
            }
        }
    }

    drop(listener);
    connections.shutdown().await;
}

fn report_panic(joined: Result<(), JoinError>, log: &Log) {
    if joined.is_err_and(|error| error.is_panic()) {
        log.error("connection task panicked", &[]);
    }
}

async fn serve_connection<S>(stream: TcpStream, peer: SocketAddr, service: S, log: Log)
where
    S: Service<Request<Incoming>, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send,
{
    let _ = stream.set_nodelay(true);
    let peer = SocketAddr::new(peer.ip().to_canonical(), peer.port());
    let service = hyper::service::service_fn(move |mut request: Request<Incoming>| {
        request.extensions_mut().insert(Peer(peer));
        service.clone().oneshot(request)
    });
    let connection = http1::Builder::new()
        .title_case_headers(true)
        .header_read_timeout(None)
        .serve_connection(TokioIo::new(stream), service);
    if let Err(error) = connection.await {
        log.debug(
            "connection ended",
            &[("error", Value::from(error.to_string()))],
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::routing::get;
    use axum::{Extension, Router};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::oneshot;

    use super::*;

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Buffer {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    fn spawn_serve(listener: TcpListener, router: Router, log: Log) -> oneshot::Sender<()> {
        let (stop, stopped) = oneshot::channel::<()>();
        tokio::spawn(async move {
            serve(
                listener,
                router,
                async {
                    let _ = stopped.await;
                },
                &log,
            )
            .await;
        });
        stop
    }

    async fn call(addr: SocketAddr, path: &str) -> String {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: speedtest.example.com\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        let _ =
            tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut answer)).await;
        String::from_utf8_lossy(&answer).into_owned()
    }

    #[tokio::test]
    async fn a_taken_port_is_named_in_the_same_words_on_every_system() {
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = taken.local_addr().unwrap().port();
        let addr = ListenAddr {
            host: "127.0.0.1".to_string(),
            port,
        };
        let error = bind(&addr).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AddrInUse);
        assert_eq!(error.to_string(), "address already in use");
    }

    #[tokio::test]
    async fn an_ipv4_client_of_the_dual_stack_listener_is_an_ipv4_peer() {
        let listener = bind(&ListenAddr::any(0)).await.unwrap();
        let local = listener.local_addr().unwrap();
        if !local.is_ipv6() {
            return;
        }
        let router = Router::new().route(
            "/peer",
            get(|Extension(Peer(peer)): Extension<Peer>| async move { peer.ip().to_string() }),
        );
        let _stop = spawn_serve(listener, router, Log::new(io::sink()));

        let answer = call(
            SocketAddr::from((Ipv4Addr::LOCALHOST, local.port())),
            "/peer",
        )
        .await;
        assert!(answer.ends_with("\r\n\r\n127.0.0.1"), "{answer}");
        let answer = call(
            SocketAddr::from((Ipv6Addr::LOCALHOST, local.port())),
            "/peer",
        )
        .await;
        assert!(answer.ends_with("\r\n\r\n::1"), "{answer}");
    }

    #[tokio::test]
    async fn a_connection_task_that_panics_leaves_an_error_line() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = Router::new().route(
            "/panic",
            get(|| async {
                panic!("a handler failed");
            }),
        );
        let buffer = Buffer::default();
        let _stop = spawn_serve(listener, router, Log::new(buffer.clone()));

        assert_eq!(call(addr, "/panic").await, "");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !buffer.text().contains("connection task panicked") {
            assert!(tokio::time::Instant::now() < deadline, "{}", buffer.text());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let line: Value = serde_json::from_str(buffer.text().trim()).unwrap();
        assert_eq!(line["level"], "ERROR");
        assert_eq!(line["msg"], "connection task panicked");
        assert!(!buffer.text().contains("a handler failed"));
    }
}
