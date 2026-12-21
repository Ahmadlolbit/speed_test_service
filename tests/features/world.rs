use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::net::{SocketAddr, TcpListener as StdListener};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cucumber::World;
use reqwest::header::HeaderMap;
use serde_json::Value;
use speed_test_service::app;
use speed_test_service::log::Log;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, oneshot};
use tokio::task::JoinHandle;

pub const WAIT_LIMIT: Duration = Duration::from_secs(30);
const SMALL_WINDOW: u32 = 16 << 10;
const START_TRIES: usize = 5;
const PORT_IN_USE: &str = "already in use";

pub type Outcome = Result<(), String>;

#[derive(Debug, World)]
#[world(init = Self::new)]
pub struct Service {
    pub settings: BTreeMap<String, String>,
    pub bad_keys: Vec<String>,
    pub addr: SocketAddr,
    pub metrics_addr: Option<SocketAddr>,
    pub log: Captured,
    pub exit_code: Option<u8>,
    pub stopped_in: Option<Duration>,
    pub answer: Option<Answer>,
    pub connection: Option<Connection>,
    pub held_port: Option<StdListener>,
    pub download: Option<JoinHandle<Result<u64, String>>>,
    pub turn: Option<Turn>,
    pub sdk_answers: Vec<crate::steps::sdk::SdkAnswer>,
    pub token: Option<String>,
    pub statuses: Vec<u16>,
    pub held: Vec<TcpStream>,
    running: Option<Running>,
}

#[derive(Debug)]
pub enum Turn {
    Shared { _guard: OwnedRwLockReadGuard<()> },
    Alone { _guard: OwnedRwLockWriteGuard<()> },
}

#[derive(Debug)]
struct Running {
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<u8>,
}

#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Captured(Arc<Mutex<Vec<u8>>>);

#[derive(Debug)]
pub struct Connection {
    stream: TcpStream,
    buffer: Vec<u8>,
    methods: VecDeque<String>,
    pub last: Option<RawAnswer>,
}

#[derive(Debug)]
pub struct RawAnswer {
    pub status: u16,
    pub head: String,
    pub body: Vec<u8>,
}

impl Service {
    fn new() -> Service {
        let addr = free_addr();
        Service {
            settings: BTreeMap::from([("HTTP_ADDR".to_string(), addr.to_string())]),
            bad_keys: Vec::new(),
            addr,
            metrics_addr: None,
            log: Captured::default(),
            exit_code: None,
            stopped_in: None,
            answer: None,
            connection: None,
            held_port: None,
            download: None,
            turn: None,
            sdk_answers: Vec::new(),
            token: None,
            statuses: Vec::new(),
            held: Vec::new(),
            running: None,
        }
    }

    pub fn set(&mut self, key: &str, value: &str) {
        self.settings.insert(key.to_string(), value.to_string());
    }

    pub fn start(&mut self) {
        let (stop, stopped) = oneshot::channel::<()>();
        let vars = self.settings.clone().into_iter().collect();
        let log = Log::new(self.log.clone());
        let task = tokio::spawn(app::run(vars, log, async move {
            let _ = stopped.await;
        }));
        self.running = Some(Running {
            stop: Some(stop),
            task,
        });
    }

    pub async fn runs(&mut self) -> Outcome {
        for _ in 0..START_TRIES {
            self.start();
            let deadline = Instant::now() + WAIT_LIMIT;
            loop {
                if self.has_ended() {
                    self.collect_exit().await?;
                    if self.held_port.is_none() && self.log.text().contains(PORT_IN_USE) {
                        self.move_to_a_new_port();
                        break;
                    }
                    return Err(format!(
                        "the service stopped with code {:?}: {}",
                        self.exit_code,
                        self.log.text()
                    ));
                }
                if self.started() && self.serving().await {
                    return Ok(());
                }
                if Instant::now() > deadline {
                    return Err("the service did not start".to_string());
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        Err(format!("every port tried was in use: {}", self.log.text()))
    }

    fn started(&self) -> bool {
        let quiet = self
            .settings
            .get("LOG_LEVEL")
            .is_some_and(|level| matches!(level.to_ascii_lowercase().as_str(), "warn" | "error"));
        quiet || self.log.text().contains("starting http server")
    }

    pub fn open_metrics_port(&mut self) {
        let addr = free_addr();
        self.metrics_addr = Some(addr);
        self.set("METRICS_ADDR", &addr.to_string());
    }

    fn move_to_a_new_port(&mut self) {
        self.addr = free_addr();
        self.set("HTTP_ADDR", &self.addr.to_string());
        if self.metrics_addr.is_some() {
            self.open_metrics_port();
        }
        self.log = Captured::default();
        self.exit_code = None;
    }

    pub async fn serving(&self) -> bool {
        matches!(
            tokio::time::timeout(Duration::from_millis(100), TcpStream::connect(self.addr)).await,
            Ok(Ok(_))
        )
    }

    fn has_ended(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| running.task.is_finished())
    }

    async fn collect_exit(&mut self) -> Outcome {
        let Some(running) = self.running.as_mut() else {
            return Ok(());
        };
        let code = (&mut running.task)
            .await
            .map_err(|error| format!("the service panicked: {error}"))?;
        self.exit_code = Some(code);
        self.running = None;
        Ok(())
    }

    pub async fn stop(&mut self) -> Outcome {
        let Some(running) = self.running.as_mut() else {
            return Ok(());
        };
        let started = Instant::now();
        if let Some(stop) = running.stop.take() {
            let _ = stop.send(());
        }
        match tokio::time::timeout(WAIT_LIMIT, &mut running.task).await {
            Ok(Ok(code)) => {
                self.exit_code = Some(code);
                self.stopped_in = Some(started.elapsed());
                self.running = None;
                Ok(())
            }
            Ok(Err(error)) => {
                self.running = None;
                Err(format!("the service panicked: {error}"))
            }
            Err(_) => {
                running.task.abort();
                self.running = None;
                Err("the service did not shut down".to_string())
            }
        }
    }

    pub async fn wait_for_exit(&mut self, refuse_serving: bool) -> Outcome {
        let deadline = Instant::now() + WAIT_LIMIT;
        while self.running.is_some() {
            if self.has_ended() {
                return self.collect_exit().await;
            }
            if refuse_serving && self.serving().await {
                return Err(format!("the service started and serves on {}", self.addr));
            }
            if Instant::now() > deadline {
                return Err("the service did not stop".to_string());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok(())
    }

    pub async fn send(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        body: Vec<u8>,
    ) -> Outcome {
        self.send_to(self.addr, method, path, headers, body).await
    }

    pub async fn send_to(
        &mut self,
        addr: SocketAddr,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        body: Vec<u8>,
    ) -> Outcome {
        let client = reqwest::Client::builder()
            .http1_only()
            .http1_title_case_headers()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(WAIT_LIMIT)
            .build()
            .map_err(|error| error.to_string())?;
        let method =
            reqwest::Method::from_bytes(method.as_bytes()).map_err(|error| error.to_string())?;
        let mut request = client.request(method, format!("http://{addr}{path}"));
        for (name, value) in headers {
            request = request.header(name, value);
        }
        if !body.is_empty() {
            request = request.body(body);
        }
        let response = request.send().await.map_err(|error| error.to_string())?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let body = response
            .bytes()
            .await
            .map_err(|error| error.to_string())?
            .to_vec();
        self.answer = Some(Answer {
            status,
            headers,
            body,
        });
        Ok(())
    }

    pub fn answer(&self) -> Result<&Answer, String> {
        self.answer
            .as_ref()
            .ok_or_else(|| "no answer has arrived".to_string())
    }

    pub async fn connect(&mut self) -> Outcome {
        let stream = TcpStream::connect(self.addr)
            .await
            .map_err(|error| format!("cannot connect to {}: {error}", self.addr))?;
        self.connection = Some(Connection {
            stream,
            buffer: Vec::new(),
            methods: VecDeque::new(),
            last: None,
        });
        Ok(())
    }

    pub async fn connect_with_small_window(&mut self) -> Outcome {
        let socket = if self.addr.is_ipv4() {
            TcpSocket::new_v4()
        } else {
            TcpSocket::new_v6()
        }
        .map_err(|error| error.to_string())?;
        socket
            .set_recv_buffer_size(SMALL_WINDOW)
            .map_err(|error| error.to_string())?;
        let stream = socket
            .connect(self.addr)
            .await
            .map_err(|error| format!("cannot connect to {}: {error}", self.addr))?;
        self.connection = Some(Connection {
            stream,
            buffer: Vec::new(),
            methods: VecDeque::new(),
            last: None,
        });
        Ok(())
    }

    pub fn connection(&mut self) -> Result<&mut Connection, String> {
        self.connection
            .as_mut()
            .ok_or_else(|| "no connection is open".to_string())
    }

    pub fn hold_port(&mut self) -> Outcome {
        let listener = StdListener::bind(self.addr).map_err(|error| error.to_string())?;
        self.held_port = Some(listener);
        Ok(())
    }
}

impl Captured {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(|error| error.into_inner()))
            .into_owned()
    }

    pub fn lines(&self) -> Vec<Value> {
        self.text()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }
}

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub enum Read {
    Bytes,
    Closed,
    TimedOut,
}

impl Connection {
    pub fn received(&self) -> usize {
        self.buffer.len()
    }

    pub async fn send(&mut self, bytes: &[u8]) -> Outcome {
        self.note_requests(bytes);
        self.stream
            .write_all(bytes)
            .await
            .map_err(|error| format!("cannot send: {error}"))
    }

    pub async fn read_some(&mut self, limit: Duration) -> Read {
        let mut chunk = [0u8; 16384];
        match tokio::time::timeout(limit, self.stream.read(&mut chunk)).await {
            Err(_) => Read::TimedOut,
            Ok(Ok(0)) | Ok(Err(_)) => Read::Closed,
            Ok(Ok(count)) => {
                self.buffer.extend_from_slice(&chunk[..count]);
                Read::Bytes
            }
        }
    }

    pub async fn head_arrived(&mut self) -> Outcome {
        let deadline = Instant::now() + WAIT_LIMIT;
        while find(&self.buffer, b"\r\n\r\n").is_none() {
            let wanted = self.buffer.len() + 1;
            self.fill(wanted, deadline, "before the head of the answer")
                .await?;
        }
        Ok(())
    }

    fn note_requests(&mut self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        for line in text.split("\r\n") {
            let mut parts = line.split(' ');
            if let (Some(method), Some(_), Some(version), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
                && version.starts_with("HTTP/")
                && !method.is_empty()
                && method.bytes().all(|byte| byte.is_ascii_uppercase())
            {
                self.methods.push_back(method.to_string());
            }
        }
    }

    async fn fill(&mut self, wanted: usize, deadline: Instant, what: &str) -> Outcome {
        while self.buffer.len() < wanted {
            match self
                .read_some(deadline.saturating_duration_since(Instant::now()))
                .await
            {
                Read::Bytes => {}
                Read::Closed => return Err(format!("the connection closed {what}")),
                Read::TimedOut => return Err(format!("nothing more arrived {what}")),
            }
        }
        Ok(())
    }

    async fn line_end(&mut self, from: usize, deadline: Instant) -> Result<usize, String> {
        loop {
            if let Some(end) = find(&self.buffer[from..], b"\r\n") {
                return Ok(from + end);
            }
            let wanted = self.buffer.len() + 1;
            self.fill(wanted, deadline, "inside a chunked body").await?;
        }
    }

    async fn chunked_body(
        &mut self,
        start: usize,
        deadline: Instant,
    ) -> Result<(Vec<u8>, usize), String> {
        let mut body = Vec::new();
        let mut at = start;
        loop {
            let end = self.line_end(at, deadline).await?;
            let size_text = String::from_utf8_lossy(&self.buffer[at..end]).into_owned();
            let size_text = size_text.split(';').next().unwrap_or_default().trim();
            let size = usize::from_str_radix(size_text, 16)
                .map_err(|_| format!("the chunk size {size_text:?} is not a number"))?;
            at = end + 2;
            if size == 0 {
                loop {
                    let end = self.line_end(at, deadline).await?;
                    let empty = end == at;
                    at = end + 2;
                    if empty {
                        return Ok((body, at));
                    }
                }
            }
            self.fill(at + size + 2, deadline, "inside a chunk").await?;
            body.extend_from_slice(&self.buffer[at..at + size]);
            at += size + 2;
        }
    }

    pub async fn read_answer(&mut self) -> Outcome {
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            if let Some(end) = find(&self.buffer, b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&self.buffer[..end]).into_owned();
                let status: u16 = head
                    .split(' ')
                    .nth(1)
                    .and_then(|status| status.parse().ok())
                    .ok_or_else(|| format!("the answer has no status: {head}"))?;
                let method = if (100..200).contains(&status) {
                    None
                } else {
                    self.methods.pop_front()
                };
                let start = end + 4;
                let bodiless = method.as_deref() == Some("HEAD")
                    || (100..200).contains(&status)
                    || status == 204
                    || status == 304;
                let (body, total) = if bodiless {
                    (Vec::new(), start)
                } else if header_value(&head, "transfer-encoding")
                    .is_some_and(|value| value.eq_ignore_ascii_case("chunked"))
                {
                    self.chunked_body(start, deadline).await?
                } else {
                    let total = start + content_length(&head);
                    self.fill(total, deadline, "inside the body").await?;
                    (self.buffer[start..total].to_vec(), total)
                };
                self.buffer.drain(..total);
                self.last = Some(RawAnswer { status, head, body });
                return Ok(());
            }
            match self
                .read_some(deadline.saturating_duration_since(Instant::now()))
                .await
            {
                Read::Bytes => {}
                Read::Closed => return Err("the connection closed before an answer".to_string()),
                Read::TimedOut => return Err("no answer arrived".to_string()),
            }
        }
    }

    pub async fn closed_within(&mut self, limit: Duration) -> Outcome {
        let deadline = Instant::now() + limit;
        loop {
            match self
                .read_some(deadline.saturating_duration_since(Instant::now()))
                .await
            {
                Read::Closed => return Ok(()),
                Read::Bytes => {}
                Read::TimedOut => {
                    return Err(format!("the connection is still open after {limit:?}"));
                }
            }
        }
    }

    pub async fn read_slowly(&mut self, per_second: usize, lasting: Duration) -> Outcome {
        let step = Duration::from_millis(100);
        let per_step = (per_second / 10).max(1);
        let end = tokio::time::Instant::now() + lasting;
        while tokio::time::Instant::now() < end {
            let tick = tokio::time::Instant::now() + step;
            let mut chunk = vec![0u8; per_step];
            match tokio::time::timeout_at(tick, self.stream.read(&mut chunk)).await {
                Ok(Ok(0)) | Ok(Err(_)) => {
                    return Err(format!(
                        "the connection closed after {} bytes",
                        self.buffer.len()
                    ));
                }
                Ok(Ok(count)) => self.buffer.extend_from_slice(&chunk[..count]),
                Err(_) => {}
            }
            tokio::time::sleep_until(tick).await;
        }
        Ok(())
    }

    pub async fn open_after(&mut self, wait: Duration) -> Outcome {
        let deadline = Instant::now() + wait;
        loop {
            match self
                .read_some(deadline.saturating_duration_since(Instant::now()))
                .await
            {
                Read::Closed => return Err(format!("the connection closed before {wait:?}")),
                Read::Bytes => {}
                Read::TimedOut => return Ok(()),
            }
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn content_length(head: &str) -> usize {
    header_value(head, "content-length")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

fn header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .find(|(got, _)| got.trim().eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

pub fn free_addr() -> SocketAddr {
    StdListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port on 127.0.0.1")
}
