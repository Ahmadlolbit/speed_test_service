use std::any::Any;
use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::Body;
use axum::response::Response;
use bytes::Bytes;
use http_body::{Frame, SizeHint};
use hyper::Request;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, watch};
use tokio::task::{JoinError, JoinSet};
use tokio::time::Instant;
use tower::{Service, ServiceExt};

use crate::config::{Config, ListenAddr};
use crate::log::Log;

const BUFFER_PAUSE: Duration = Duration::from_millis(10);
const LINGER: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer(pub SocketAddr);

#[derive(Clone, Debug)]
pub struct Wire(Arc<WireState>);

struct WireState {
    cut: Notify,
    opened: Instant,
    wrote_after_ms: AtomicU64,
    held: Mutex<Vec<Box<dyn Any + Send>>>,
}

impl std::fmt::Debug for WireState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WireState")
            .field("opened", &self.opened)
            .field("wrote_after_ms", &self.wrote_after_ms)
            .finish_non_exhaustive()
    }
}

impl Wire {
    pub fn new() -> Wire {
        Wire(Arc::new(WireState {
            cut: Notify::new(),
            opened: Instant::now(),
            wrote_after_ms: AtomicU64::new(0),
            held: Mutex::new(Vec::new()),
        }))
    }

    pub fn hold_until_flushed(&self, item: Box<dyn Any + Send>) {
        self.0
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(item);
    }

    fn flushed(&self) {
        let held = std::mem::take(&mut *self.0.held.lock().unwrap_or_else(PoisonError::into_inner));
        drop(held);
    }

    pub fn holds(&self) -> usize {
        self.0
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    pub fn cut(&self) {
        self.0.cut.notify_one();
    }

    pub async fn cut_done(&self) {
        self.0.cut.notified().await;
    }

    pub fn wrote(&self) {
        let elapsed = u64::try_from(self.0.opened.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.0.wrote_after_ms.fetch_max(elapsed, Ordering::Relaxed);
    }

    pub fn last_write(&self) -> Instant {
        self.0.opened + Duration::from_millis(self.0.wrote_after_ms.load(Ordering::Relaxed))
    }
}

impl Default for Wire {
    fn default() -> Wire {
        Wire::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    pub header: Duration,
    pub idle: Duration,
    pub grace: Duration,
}

impl Timeouts {
    pub fn from_config(config: &Config) -> Timeouts {
        Timeouts {
            header: config.header_timeout,
            idle: config.idle_timeout,
            grace: config.shutdown_grace,
        }
    }
}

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

pub async fn serve<S>(
    listener: TcpListener,
    service: S,
    timeouts: Timeouts,
    stop: impl Future<Output = ()>,
    log: &Log,
) where
    S: Service<Request<Incoming>, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send,
{
    let mut stop = std::pin::pin!(stop);
    let (stopping, stopped) = watch::channel(false);
    let mut connections = JoinSet::new();

    loop {
        tokio::select! {
            () = &mut stop => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    connections.spawn(serve_connection(
                        stream,
                        peer,
                        service.clone(),
                        timeouts,
                        stopped.clone(),
                        log.clone(),
                    ));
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
    let _ = stopping.send(true);
    let drained = tokio::time::timeout(timeouts.grace, async {
        while let Some(joined) = connections.join_next().await {
            report_panic(joined, log);
        }
    })
    .await;
    if drained.is_err() {
        log.warn(
            "shutdown grace ended, cutting running calls",
            &[("connections", Value::from(connections.len()))],
        );
        connections.shutdown().await;
    }
}

fn report_panic(joined: Result<(), JoinError>, log: &Log) {
    if joined.is_err_and(|error| error.is_panic()) {
        log.error("connection task panicked", &[]);
    }
}

async fn serve_connection<S>(
    stream: TcpStream,
    peer: SocketAddr,
    service: S,
    timeouts: Timeouts,
    mut stopped: watch::Receiver<bool>,
    log: Log,
) where
    S: Service<Request<Incoming>, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send,
{
    let _ = stream.set_nodelay(true);
    let peer = SocketAddr::new(peer.ip().to_canonical(), peer.port());
    let clock = Arc::new(Clock::new(timeouts));
    let wire = Wire::new();
    let io = TokioIo::new(Watched {
        stream: Some(stream),
        clock: clock.clone(),
        wire: wire.clone(),
        log: log.clone(),
        pause: None,
    });
    let calls = clock.clone();
    let wires = wire.clone();
    let service = hyper::service::service_fn(move |mut request: Request<Incoming>| {
        request.extensions_mut().insert(Peer(peer));
        request.extensions_mut().insert(wires.clone());
        let call = Call::start(calls.clone());
        let answer = service.clone().oneshot(request);
        async move {
            let response = answer.await?;
            Ok::<_, Infallible>(response.map(|body| Tracked { body, _call: call }))
        }
    });
    let connection = http1::Builder::new()
        .title_case_headers(true)
        .header_read_timeout(None)
        .serve_connection(io, service);
    let mut connection = std::pin::pin!(connection);
    let mut stopping = false;

    loop {
        let deadline = clock.deadline();
        let expiry = async {
            match deadline {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            result = connection.as_mut() => {
                if let Err(error) = result {
                    log.debug("connection ended", &[("error", Value::from(chain(&error)))]);
                }
                return;
            }
            () = expiry => {
                if clock.expired() {
                    return;
                }
            }
            () = clock.changed.notified() => {}
            () = wire.cut_done() => {
                log.debug("connection cut", &[]);
                return;
            }
            _ = stopped.changed(), if !stopping => {
                if !clock.in_call() {
                    return;
                }
                stopping = true;
                connection.as_mut().graceful_shutdown();
            }
        }
    }
}

struct Clock {
    timeouts: Timeouts,
    state: Mutex<ClockState>,
    changed: Notify,
}

struct ClockState {
    waiting: Waiting,
    calls: usize,
    deadline: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Waiting {
    ForHeader,
    ForNextCall,
}

impl Clock {
    fn new(timeouts: Timeouts) -> Clock {
        Clock {
            timeouts,
            state: Mutex::new(ClockState {
                waiting: Waiting::ForHeader,
                calls: 0,
                deadline: Some(Instant::now() + timeouts.header),
            }),
            changed: Notify::new(),
        }
    }

    fn deadline(&self) -> Option<Instant> {
        self.lock().deadline
    }

    fn expired(&self) -> bool {
        self.lock()
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
    }

    fn in_call(&self) -> bool {
        self.lock().calls > 0
    }

    fn bytes_arrived(&self) {
        let mut state = self.lock();
        if state.calls == 0 && state.waiting == Waiting::ForNextCall {
            state.waiting = Waiting::ForHeader;
            state.deadline = Some(Instant::now() + self.timeouts.header);
            drop(state);
            self.changed.notify_one();
        }
    }

    fn call_started(&self) {
        let mut state = self.lock();
        state.calls += 1;
        state.deadline = None;
        drop(state);
        self.changed.notify_one();
    }

    fn call_ended(&self) {
        let mut state = self.lock();
        state.calls = state.calls.saturating_sub(1);
        if state.calls == 0 {
            state.waiting = Waiting::ForNextCall;
            state.deadline = Some(Instant::now() + self.timeouts.idle);
        }
        drop(state);
        self.changed.notify_one();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ClockState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Call(Arc<Clock>);

impl Call {
    fn start(clock: Arc<Clock>) -> Call {
        clock.call_started();
        Call(clock)
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        self.0.call_ended();
    }
}

struct Tracked {
    body: Body,
    _call: Call,
}

impl http_body::Body for Tracked {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        Pin::new(&mut self.get_mut().body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

struct Watched {
    stream: Option<TcpStream>,
    clock: Arc<Clock>,
    wire: Wire,
    log: Log,
    pause: Option<Pin<Box<tokio::time::Sleep>>>,
}

fn out_of_buffers(error: &io::Error) -> bool {
    let code = if cfg!(target_os = "linux") {
        105
    } else if cfg!(windows) {
        10055
    } else {
        55
    };
    error.raw_os_error() == Some(code)
}

fn chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

impl Watched {
    fn send(
        &mut self,
        cx: &mut Context<'_>,
        write: impl FnOnce(Pin<&mut TcpStream>, &mut Context<'_>) -> Poll<io::Result<usize>>,
    ) -> Poll<io::Result<usize>> {
        if let Some(pause) = self.pause.as_mut() {
            if pause.as_mut().poll(cx).is_pending() {
                return Poll::Pending;
            }
            self.pause = None;
        }
        let result = match self.stream() {
            Ok(stream) => write(stream, cx),
            Err(error) => Poll::Ready(Err(error)),
        };
        if let Poll::Ready(Err(error)) = &result
            && out_of_buffers(error)
        {
            let mut pause = Box::pin(tokio::time::sleep(BUFFER_PAUSE));
            if pause.as_mut().poll(cx).is_pending() {
                self.pause = Some(pause);
            } else {
                cx.waker().wake_by_ref();
            }
            return Poll::Pending;
        }
        self.written(result)
    }

    fn written(&self, result: Poll<io::Result<usize>>) -> Poll<io::Result<usize>> {
        match &result {
            Poll::Ready(Ok(written)) if *written > 0 => self.wire.wrote(),
            Poll::Ready(Err(error))
                if !matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe
                ) =>
            {
                self.log.warn(
                    "write failed",
                    &[
                        ("error", Value::from(chain(error))),
                        ("os_error", Value::from(error.raw_os_error())),
                    ],
                );
            }
            _ => {}
        }
        result
    }

    fn stream(&mut self) -> io::Result<Pin<&mut TcpStream>> {
        self.stream
            .as_mut()
            .map(Pin::new)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotConnected))
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.wire.flushed();
        if let (Some(stream), Ok(runtime)) =
            (self.stream.take(), tokio::runtime::Handle::try_current())
        {
            runtime.spawn(linger(stream));
        }
    }
}

async fn linger(mut stream: TcpStream) {
    let _ = stream.shutdown().await;
    let _ = tokio::time::timeout(LINGER, async {
        let mut discarded = [0u8; 16384];
        while matches!(stream.read(&mut discarded).await, Ok(read) if read > 0) {}
    })
    .await;
}

impl AsyncRead for Watched {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let result = match this.stream() {
            Ok(stream) => stream.poll_read(cx, buf),
            Err(error) => Poll::Ready(Err(error)),
        };
        if matches!(result, Poll::Ready(Ok(()))) && buf.filled().len() > before {
            this.clock.bytes_arrived();
        }
        result
    }
}

impl AsyncWrite for Watched {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.get_mut()
            .send(cx, |stream, cx| stream.poll_write(cx, buf))
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.get_mut()
            .send(cx, |stream, cx| stream.poll_write_vectored(cx, bufs))
    }

    fn is_write_vectored(&self) -> bool {
        self.stream
            .as_ref()
            .is_some_and(TcpStream::is_write_vectored)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let result = match this.stream() {
            Ok(stream) => stream.poll_flush(cx),
            Err(error) => Poll::Ready(Err(error)),
        };
        if let Poll::Ready(Ok(())) = result {
            this.wire.flushed();
        }
        result
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut().stream() {
            Ok(stream) => stream.poll_shutdown(cx),
            Err(error) => Poll::Ready(Err(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use axum::routing::get;
    use axum::{Extension, Router};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::oneshot;

    use super::*;

    const REQUEST: &[u8] = b"GET /slow HTTP/1.1\r\nHost: speedtest.example.com\r\n\r\n";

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

    struct Running {
        addr: SocketAddr,
        stop: oneshot::Sender<()>,
        served: tokio::task::JoinHandle<()>,
    }

    fn spawn_serve(listener: TcpListener, router: Router, grace: Duration, log: Log) -> Running {
        let addr = listener.local_addr().unwrap();
        let timeouts = Timeouts {
            header: Duration::from_secs(5),
            idle: Duration::from_secs(60),
            grace,
        };
        let (stop, stopped) = oneshot::channel::<()>();
        let served = tokio::spawn(async move {
            serve(
                listener,
                router,
                timeouts,
                async {
                    let _ = stopped.await;
                },
                &log,
            )
            .await;
        });
        Running { addr, stop, served }
    }

    async fn start_slow(answer_after: Duration, grace: Duration) -> (Running, Arc<Notify>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let started = Arc::new(Notify::new());
        let call_started = started.clone();
        let router = Router::new().route(
            "/slow",
            get(move || async move {
                call_started.notify_one();
                tokio::time::sleep(answer_after).await;
                "done"
            }),
        );
        let running = spawn_serve(listener, router, grace, Log::new(io::sink()));
        (running, started)
    }

    async fn read_to_end(stream: &mut TcpStream) -> String {
        let mut text = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut text)).await;
        String::from_utf8_lossy(&text).into_owned()
    }

    async fn call(addr: SocketAddr, path: &str) -> String {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: speedtest.example.com\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        read_to_end(&mut stream).await
    }

    async fn wait_for(started: &Notify) {
        tokio::time::timeout(Duration::from_secs(10), started.notified())
            .await
            .expect("the call started");
    }

    #[tokio::test]
    async fn a_running_call_finishes_at_a_stop() {
        let (running, started) =
            start_slow(Duration::from_millis(300), Duration::from_secs(10)).await;
        let mut stream = TcpStream::connect(running.addr).await.unwrap();
        stream.write_all(REQUEST).await.unwrap();
        wait_for(&started).await;
        running.stop.send(()).unwrap();

        let answer = read_to_end(&mut stream).await;
        assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
        assert!(answer.ends_with("done"), "{answer}");
        tokio::time::timeout(Duration::from_secs(5), running.served)
            .await
            .expect("the server ended")
            .unwrap();
    }

    #[tokio::test]
    async fn the_grace_cuts_a_call_that_runs_too_long() {
        let (running, started) =
            start_slow(Duration::from_secs(30), Duration::from_millis(200)).await;
        let mut stream = TcpStream::connect(running.addr).await.unwrap();
        stream.write_all(REQUEST).await.unwrap();
        wait_for(&started).await;
        let stopped_at = Instant::now();
        running.stop.send(()).unwrap();

        tokio::time::timeout(Duration::from_secs(5), running.served)
            .await
            .expect("the server ended")
            .unwrap();
        assert!(stopped_at.elapsed() < Duration::from_secs(2));
        assert_eq!(read_to_end(&mut stream).await, "");
    }

    #[tokio::test]
    async fn a_stop_takes_no_new_connection() {
        let (running, _) = start_slow(Duration::ZERO, Duration::from_secs(10)).await;
        running.stop.send(()).unwrap();
        running.served.await.unwrap();
        assert!(TcpStream::connect(running.addr).await.is_err());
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
        let _running = spawn_serve(listener, router, Duration::ZERO, Log::new(io::sink()));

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
        let router = Router::new().route(
            "/panic",
            get(|| async {
                panic!("a handler failed");
            }),
        );
        let buffer = Buffer::default();
        let running = spawn_serve(listener, router, Duration::ZERO, Log::new(buffer.clone()));

        assert_eq!(call(running.addr, "/panic").await, "");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !buffer.text().contains("connection task panicked") {
            assert!(Instant::now() < deadline, "{}", buffer.text());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let line: Value = serde_json::from_str(buffer.text().trim()).unwrap();
        assert_eq!(line["level"], "ERROR");
        assert_eq!(line["msg"], "connection task panicked");
        assert!(!buffer.text().contains("a handler failed"));
    }

    #[test]
    fn only_no_buffer_space_counts_as_out_of_buffers() {
        let code = if cfg!(target_os = "linux") {
            105
        } else if cfg!(windows) {
            10055
        } else {
            55
        };
        assert!(out_of_buffers(&io::Error::from_raw_os_error(code)));
        assert!(!out_of_buffers(&io::Error::from(io::ErrorKind::BrokenPipe)));
        assert!(!out_of_buffers(&io::Error::other("no buffer space")));
    }

    #[test]
    fn a_held_item_lives_until_the_next_flush() {
        let wire = Wire::new();
        let item = Arc::new(());
        wire.hold_until_flushed(Box::new(item.clone()));
        assert_eq!(wire.holds(), 1);
        assert_eq!(Arc::strong_count(&item), 2);
        wire.flushed();
        assert_eq!(wire.holds(), 0);
        assert_eq!(Arc::strong_count(&item), 1);
    }

    #[test]
    fn an_error_is_written_with_its_whole_chain() {
        let inner = io::Error::other("no buffer space available");
        let outer = io::Error::other(Wrapped(inner));
        assert_eq!(chain(&outer), "while writing: no buffer space available");
    }

    #[derive(Debug)]
    struct Wrapped(io::Error);

    impl std::fmt::Display for Wrapped {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("while writing")
        }
    }

    impl std::error::Error for Wrapped {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }

    #[test]
    fn the_clock_waits_for_a_header_then_a_call_then_the_next_call() {
        let timeouts = Timeouts {
            header: Duration::from_secs(5),
            idle: Duration::from_secs(60),
            grace: Duration::ZERO,
        };
        let clock = Arc::new(Clock::new(timeouts));
        let header_deadline = clock.deadline().unwrap();
        assert!(header_deadline <= Instant::now() + timeouts.header);

        clock.bytes_arrived();
        assert_eq!(clock.deadline(), Some(header_deadline));
        assert!(!clock.in_call());

        let call = Call::start(clock.clone());
        assert_eq!(clock.deadline(), None);
        assert!(clock.in_call());
        clock.bytes_arrived();
        assert_eq!(clock.deadline(), None);

        drop(call);
        let idle_deadline = clock.deadline().unwrap();
        assert!(idle_deadline > Instant::now() + timeouts.header);

        clock.bytes_arrived();
        let next_header_deadline = clock.deadline().unwrap();
        assert!(next_header_deadline <= Instant::now() + timeouts.header);
        assert!(!clock.expired());
    }
}
