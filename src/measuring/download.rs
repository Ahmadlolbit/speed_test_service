use std::pin::Pin;
use std::task::{Context, Poll};

use axum::Router;
use axum::body::Body;
use axum::extract::rejection::PathRejection;
use std::time::Duration;

use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use bytes::Bytes;
use http_body::{Frame, SizeHint};

use crate::answer;
use crate::call::Call;
use crate::checks::Check;
use crate::metrics::Direction;
use crate::server::Wire;

use super::files::TestFiles;
use super::stall::Watchdog;
use super::transfer::{Transfer, Transfers};

pub const BLOCK_SIZE: usize = 8 << 20;
const CHUNK_SIZE: u64 = 256 << 10;

#[derive(Clone, Debug)]
pub struct Block(Bytes);

#[derive(Clone)]
struct Downloads {
    files: TestFiles,
    block: Block,
    stall_timeout: Option<Duration>,
    transfers: Transfers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Whole,
    Part { start: u64, end: u64 },
    Unsatisfiable,
}

impl Block {
    pub fn random() -> Block {
        let mut bytes = vec![0u8; BLOCK_SIZE];
        getrandom::fill(&mut bytes).expect("the system gives random bytes");
        Block(Bytes::from(bytes))
    }
}

pub fn routes(
    files: TestFiles,
    block: Block,
    stall_timeout: Option<Duration>,
    transfers: Transfers,
) -> Router {
    Router::new()
        .route("/download/{fileName}", get(download))
        .with_state(Downloads {
            files,
            block,
            stall_timeout,
            transfers,
        })
}

async fn download(
    State(downloads): State<Downloads>,
    method: Method,
    call: Option<Extension<Call>>,
    check: Option<Extension<Check>>,
    wire: Option<Extension<Wire>>,
    name: Result<Path<String>, PathRejection>,
    headers: HeaderMap,
) -> Response {
    let Some(file) = name
        .ok()
        .and_then(|Path(name)| downloads.files.find(&name).cloned())
    else {
        return answer::error(
            StatusCode::NOT_FOUND,
            "unknown_file",
            "No test file has this name.",
        );
    };
    let size = file.size;

    let (status, start, end) = match wanted(headers.get(header::RANGE), size) {
        Wanted::Whole => (StatusCode::OK, 0, size),
        Wanted::Part { start, end } => (StatusCode::PARTIAL_CONTENT, start, end),
        Wanted::Unsatisfiable => {
            let mut response = answer::error(
                StatusCode::RANGE_NOT_SATISFIABLE,
                "invalid_range",
                "The range is not one range inside the file.",
            );
            set(
                &mut response,
                header::CONTENT_RANGE,
                format!("bytes */{size}"),
            );
            set(&mut response, header::CACHE_CONTROL, "no-store".to_string());
            return response;
        }
    };

    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        let place = match check
            .map(|Extension(check)| check.start(Direction::Download, Some(end - start)))
        {
            None => None,
            Some(Ok(place)) => Some(place),
            Some(Err(refused)) => return refused,
        };
        let wire = wire.map(|Extension(wire)| wire);
        let watchdog = Watchdog::start(downloads.stall_timeout, wire.clone());
        let transfer = match downloads
            .transfers
            .begin(Direction::Download, watchdog, place)
        {
            Ok(transfer) => transfer,
            Err(refused) => return refused,
        };
        Body::new(FileBody {
            block: downloads.block.0.clone(),
            position: start,
            end,
            call: call.map(|Extension(call)| call),
            transfer: Some(transfer),
            wire,
        })
    };
    let mut response = Response::new(body);
    *response.status_mut() = status;
    set(
        &mut response,
        header::CONTENT_TYPE,
        "application/octet-stream".to_string(),
    );
    set(&mut response, header::CACHE_CONTROL, "no-store".to_string());
    set(&mut response, header::ACCEPT_RANGES, "bytes".to_string());
    set(
        &mut response,
        header::CONTENT_LENGTH,
        (end - start).to_string(),
    );
    if status == StatusCode::PARTIAL_CONTENT {
        set(
            &mut response,
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{size}", end - 1),
        );
    }
    response
}

fn set(response: &mut Response, name: header::HeaderName, value: String) {
    if let Ok(value) = HeaderValue::from_str(&value) {
        response.headers_mut().insert(name, value);
    }
}

pub fn wanted(range: Option<&HeaderValue>, size: u64) -> Wanted {
    let Some(range) = range else {
        return Wanted::Whole;
    };
    let Ok(range) = range.to_str() else {
        return Wanted::Unsatisfiable;
    };
    if range.is_empty() {
        return Wanted::Whole;
    }
    let Some(specs) = range.strip_prefix("bytes=") else {
        return Wanted::Unsatisfiable;
    };
    let specs: Vec<&str> = specs
        .split(',')
        .map(|spec| spec.trim_matches([' ', '\t']))
        .filter(|spec| !spec.is_empty())
        .collect();
    let [spec] = specs.as_slice() else {
        return Wanted::Unsatisfiable;
    };
    let Some((first, last)) = spec.split_once('-') else {
        return Wanted::Unsatisfiable;
    };
    let first = first.trim_matches([' ', '\t']);
    let last = last.trim_matches([' ', '\t']);
    if first.is_empty() {
        return match number(last) {
            Some(length) if length > 0 => Wanted::Part {
                start: size - length.min(size),
                end: size,
            },
            _ => Wanted::Unsatisfiable,
        };
    }
    let Some(start) = number(first) else {
        return Wanted::Unsatisfiable;
    };
    if start >= size {
        return Wanted::Unsatisfiable;
    }
    if last.is_empty() {
        return Wanted::Part { start, end: size };
    }
    match number(last) {
        Some(last) if last >= start => Wanted::Part {
            start,
            end: last.saturating_add(1).min(size),
        },
        _ => Wanted::Unsatisfiable,
    }
}

fn number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

pub struct FileBody {
    block: Bytes,
    position: u64,
    end: u64,
    call: Option<Call>,
    transfer: Option<Transfer>,
    wire: Option<Wire>,
}

impl http_body::Body for FileBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let this = self.get_mut();
        if this.position >= this.end {
            return Poll::Ready(None);
        }
        let block_size = this.block.len() as u64;
        let offset = this.position % block_size;
        let length = (this.end - this.position)
            .min(block_size - offset)
            .min(CHUNK_SIZE);
        let chunk = this
            .block
            .slice(offset as usize..(offset + length) as usize);
        this.position += length;
        if let Some(call) = &this.call {
            call.count(length);
        }
        if let Some(transfer) = &this.transfer {
            transfer.moved(length);
        }
        if this.position >= this.end
            && let (Some(transfer), Some(wire)) = (this.transfer.take(), &this.wire)
        {
            wire.hold_until_flushed(Box::new(transfer));
        }
        Poll::Ready(Some(Ok(Frame::data(chunk))))
    }

    fn is_end_stream(&self) -> bool {
        self.position >= self.end
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.end.saturating_sub(self.position))
    }
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    fn range(text: &str, size: u64) -> Wanted {
        wanted(Some(&HeaderValue::from_str(text).unwrap()), size)
    }

    fn part(start: u64, end: u64) -> Wanted {
        Wanted::Part { start, end }
    }

    #[test]
    fn one_range_of_each_form_is_read() {
        let cases = [
            ("bytes=0-99", part(0, 100)),
            ("bytes=10-10", part(10, 11)),
            ("bytes=900-", part(900, 1000)),
            ("bytes=-100", part(900, 1000)),
            ("bytes=-5000", part(0, 1000)),
            ("bytes=990-5000", part(990, 1000)),
            ("bytes= 0 - 9 ", part(0, 10)),
            ("bytes=0-9,", part(0, 10)),
        ];
        for (text, want) in cases {
            assert_eq!(range(text, 1000), want, "{text}");
        }
    }

    #[test]
    fn no_range_is_the_whole_file() {
        assert_eq!(wanted(None, 1000), Wanted::Whole);
        assert_eq!(range("", 1000), Wanted::Whole);
    }

    #[test]
    fn anything_else_is_unsatisfiable() {
        for text in [
            "bytes=1000-",
            "bytes=1000-1001",
            "bytes=5-4",
            "bytes=-0",
            "bytes=0-1,5-6",
            "bytes=",
            "bytes=-",
            "bytes=a-b",
            "bytes=+1-2",
            "bytes=0--1",
            "items=0-1",
            "Bytes=0-1",
            "bytes=0",
            "bytes=99999999999999999999-",
        ] {
            assert_eq!(range(text, 1000), Wanted::Unsatisfiable, "{text}");
        }
    }

    async fn read(block: &Bytes, start: u64, end: u64) -> Bytes {
        FileBody {
            block: block.clone(),
            position: start,
            end,
            call: None,
            transfer: None,
            wire: None,
        }
        .collect()
        .await
        .unwrap()
        .to_bytes()
    }

    #[tokio::test]
    async fn byte_i_of_a_file_is_byte_i_mod_the_block() {
        let block = Bytes::from((0..=255u8).cycle().take(1000).collect::<Vec<u8>>());
        let got = read(&block, 990, 3010).await;
        assert_eq!(got.len(), 2020);
        for (index, byte) in got.iter().enumerate() {
            let position = 990 + index;
            assert_eq!(*byte, block[position % 1000], "byte {position}");
        }
    }

    #[tokio::test]
    async fn a_range_read_twice_gives_the_same_bytes() {
        let block = Block::random();
        let start = BLOCK_SIZE as u64 - 1000;
        let first = read(&block.0, start, start + 600_000).await;
        let second = read(&block.0, start, start + 600_000).await;
        assert_eq!(first, second);
        assert_eq!(first[1000..2000], block.0[..1000]);
    }

    #[test]
    fn the_size_hint_is_what_is_left() {
        let body = FileBody {
            block: Bytes::from_static(b"abc"),
            position: 2,
            end: 10,
            call: None,
            transfer: None,
            wire: None,
        };
        assert_eq!(http_body::Body::size_hint(&body).exact(), Some(8));
    }
}
