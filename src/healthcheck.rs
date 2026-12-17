use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::config::{Config, ListenAddr, Vars};

pub const LIMIT: Duration = Duration::from_secs(2);

const REQUEST: &[u8] = b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
const MAX_STATUS_LINE: usize = 1024;

pub async fn run(vars: &Vars) -> u8 {
    match addr(vars) {
        Some(addr) if healthy(&addr, LIMIT).await => 0,
        _ => 1,
    }
}

pub fn addr(vars: &Vars) -> Option<ListenAddr> {
    let http_addr: Vars = vars
        .get("HTTP_ADDR")
        .map(|value| ("HTTP_ADDR".to_string(), value.clone()))
        .into_iter()
        .collect();
    Config::load(&http_addr).ok().map(|config| config.http_addr)
}

pub async fn healthy(addr: &ListenAddr, limit: Duration) -> bool {
    matches!(tokio::time::timeout(limit, status(addr)).await, Ok(Ok(200)))
}

async fn connect(addr: &ListenAddr) -> io::Result<TcpStream> {
    match addr.host.as_str() {
        "" | "0.0.0.0" | "::" => match TcpStream::connect((Ipv4Addr::LOCALHOST, addr.port)).await {
            Ok(stream) => Ok(stream),
            Err(_) => TcpStream::connect((Ipv6Addr::LOCALHOST, addr.port)).await,
        },
        host => TcpStream::connect((host, addr.port)).await,
    }
}

async fn status(addr: &ListenAddr) -> io::Result<u16> {
    let mut stream = connect(addr).await?;
    stream.write_all(REQUEST).await?;
    let mut line = Vec::new();
    let mut chunk = [0u8; 256];
    while !line.windows(2).any(|pair| pair == b"\r\n") {
        let read = stream.read(&mut chunk).await?;
        if read == 0 || line.len() > MAX_STATUS_LINE {
            return Err(io::ErrorKind::InvalidData.into());
        }
        line.extend_from_slice(&chunk[..read]);
    }
    parse_status(&line).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn parse_status(head: &[u8]) -> Option<u16> {
    let line = head.split(|byte| *byte == b'\r').next()?;
    let line = std::str::from_utf8(line).ok()?;
    let mut parts = line.split(' ');
    let version = parts.next()?;
    let code = parts.next()?;
    if !version.starts_with("HTTP/1.") || code.len() != 3 {
        return None;
    }
    code.parse().ok()
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, TcpListener as StdListener};

    use tokio::net::TcpListener;
    use tokio::sync::oneshot;
    use tokio::time::Instant;

    use super::*;
    use crate::app;
    use crate::log::Log;

    const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK";

    fn free_port() -> u16 {
        StdListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn vars(pairs: &[(&str, &str)]) -> Vars {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    async fn check(http_addr: &str) -> u8 {
        run(&vars(&[("HTTP_ADDR", http_addr)])).await
    }

    async fn answering_on(ip: IpAddr, answer: &'static [u8]) -> u16 {
        let listener = TcpListener::bind((ip, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = [0u8; 512];
                let _ = stream.read(&mut request).await;
                let _ = stream.write_all(answer).await;
            }
        });
        port
    }

    async fn answering(answer: &'static [u8]) -> u16 {
        answering_on(IpAddr::V4(Ipv4Addr::LOCALHOST), answer).await
    }

    #[test]
    fn the_address_comes_from_http_addr() {
        let cases = [
            (None, "", 8080),
            (Some(""), "", 8080),
            (Some(":9090"), "", 9090),
            (Some("0.0.0.0:7070"), "0.0.0.0", 7070),
            (Some("[::]:6060"), "::", 6060),
            (Some("[::1]:5050"), "::1", 5050),
            (Some("localhost:4040"), "localhost", 4040),
        ];
        for (raw, host, port) in cases {
            let given = raw
                .map(|raw| vars(&[("HTTP_ADDR", raw)]))
                .unwrap_or_default();
            let found = addr(&given).expect("an address");
            assert_eq!((found.host.as_str(), found.port), (host, port), "{raw:?}");
        }
        assert_eq!(addr(&vars(&[("HTTP_ADDR", "8080")])), None);
    }

    #[test]
    fn other_settings_do_not_matter() {
        let found = addr(&vars(&[("HTTP_ADDR", ":9090"), ("LOG_LEVEL", "loud")]));
        assert_eq!(found.map(|found| found.port), Some(9090));
    }

    #[test]
    fn only_a_status_line_of_200_counts() {
        assert_eq!(parse_status(b"HTTP/1.1 200 OK\r\n"), Some(200));
        assert_eq!(parse_status(b"HTTP/1.0 200 OK\r\n"), Some(200));
        assert_eq!(
            parse_status(b"HTTP/1.1 503 Service Unavailable\r\n"),
            Some(503)
        );
        assert_eq!(parse_status(b"SSH-2.0-OpenSSH_9.9\r\n"), None);
        assert_eq!(parse_status(b"HTTP/1.1 2000 OK\r\n"), None);
    }

    #[tokio::test]
    async fn a_running_service_is_healthy() {
        let port = free_port();
        let (stop, stopped) = oneshot::channel::<()>();
        let service = tokio::spawn(app::run(
            vars(&[("HTTP_ADDR", &format!("127.0.0.1:{port}"))]),
            Log::new(io::sink()),
            async move {
                let _ = stopped.await;
            },
        ));
        let deadline = Instant::now() + Duration::from_secs(10);
        while TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .is_err()
        {
            assert!(Instant::now() < deadline, "the service did not start");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        assert_eq!(check(&format!(":{port}")).await, 0);

        stop.send(()).unwrap();
        assert_eq!(service.await.unwrap(), 0);
    }

    #[tokio::test]
    async fn a_service_on_ipv4_is_found_by_every_form_that_reaches_it() {
        let port = answering_on(IpAddr::V4(Ipv4Addr::LOCALHOST), OK).await;
        for form in [
            format!(":{port}"),
            format!("0.0.0.0:{port}"),
            format!("[::]:{port}"),
            format!("127.0.0.1:{port}"),
            format!("localhost:{port}"),
        ] {
            assert_eq!(check(&form).await, 0, "{form}");
        }
        assert_eq!(check(&format!("[::1]:{port}")).await, 1);
    }

    #[tokio::test]
    async fn a_service_on_ipv6_only_is_found_by_every_form_that_reaches_it() {
        let port = answering_on(IpAddr::V6(Ipv6Addr::LOCALHOST), OK).await;
        for form in [
            format!(":{port}"),
            format!("0.0.0.0:{port}"),
            format!("[::]:{port}"),
            format!("[::1]:{port}"),
            format!("localhost:{port}"),
        ] {
            assert_eq!(check(&form).await, 0, "{form}");
        }
        assert_eq!(check(&format!("127.0.0.1:{port}")).await, 1);
    }

    #[tokio::test]
    async fn no_service_is_not_healthy() {
        let port = free_port();
        assert_eq!(check(&format!(":{port}")).await, 1);
        assert_eq!(check(&format!("localhost:{port}")).await, 1);
    }

    #[tokio::test]
    async fn a_host_that_does_not_resolve_is_not_healthy() {
        assert_eq!(check("nowhere.invalid:8080").await, 1);
    }

    #[tokio::test]
    async fn a_port_that_answers_something_else_is_not_healthy() {
        for answer in [
            &b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"[..],
            b"HTTP/1.1 503 Service Unavailable\r\n\r\n",
            b"SSH-2.0-OpenSSH_9.9\r\n",
            b"",
        ] {
            let port = answering(answer).await;
            assert_eq!(
                check(&format!(":{port}")).await,
                1,
                "{}",
                String::from_utf8_lossy(answer)
            );
        }
    }

    #[tokio::test]
    async fn a_port_that_never_answers_is_given_up_after_two_seconds() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let started = Instant::now();

        assert_eq!(check(&format!(":{port}")).await, 1);

        let waited = started.elapsed();
        assert!(waited >= LIMIT, "{waited:?}");
        assert!(waited < LIMIT + Duration::from_secs(1), "{waited:?}");
        drop(listener);
    }

    #[tokio::test]
    async fn a_bad_http_addr_is_not_healthy() {
        assert_eq!(check("8080").await, 1);
    }
}
