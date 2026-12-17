use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use time::OffsetDateTime;
use tokio::time::{Instant, MissedTickBehavior};
use uuid::Uuid;

use crate::access::Caller;
use crate::answer;
use crate::call::Call;
use crate::config::Config;
use crate::metrics::Direction;

pub const KEPT_AFTER_TOKEN: Duration = Duration::from_secs(60);
pub const SWEEP_PERIOD: Duration = Duration::from_secs(10);
const MIN_CAPACITY: usize = 1024;
const LONGEST_LIFE: Duration = Duration::from_secs(100 * 365 * 86_400);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    pub download_bytes: Option<u64>,
    pub upload_bytes: Option<u64>,
    pub transfers: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct Checks(Arc<Book>);

#[derive(Debug)]
struct Book {
    limits: Limits,
    leeway: Duration,
    entries: Mutex<HashMap<Uuid, Check>>,
}

#[derive(Clone, Debug)]
pub struct Check(Arc<Entry>);

#[derive(Debug)]
struct Entry {
    limits: Limits,
    started_at: OffsetDateTime,
    ends: Instant,
    usage: Mutex<Usage>,
}

#[derive(Debug, Default)]
struct Usage {
    download: Bytes,
    upload: Bytes,
    transfers: usize,
    result: Taking,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Taking {
    #[default]
    Open,
    Busy,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unclaimed {
    BeingWritten,
    Kept,
}

#[derive(Debug)]
pub struct Claim {
    check: Check,
    finished: bool,
}

#[derive(Debug, Default)]
struct Bytes {
    held: u64,
    moved: u64,
}

#[derive(Debug)]
pub struct Place {
    check: Check,
    direction: Direction,
    reserved: u64,
    sent: AtomicU64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moved {
    pub download: u64,
    pub upload: u64,
}

impl Limits {
    pub fn from_config(config: &Config) -> Limits {
        Limits {
            download_bytes: config.check_max_download_bytes,
            upload_bytes: config.check_max_upload_bytes,
            transfers: config.check_max_transfers,
        }
    }

    fn bytes(&self, direction: Direction) -> Option<u64> {
        match direction {
            Direction::Download => self.download_bytes,
            Direction::Upload => self.upload_bytes,
        }
    }
}

impl Checks {
    pub fn new(limits: Limits, leeway: Duration) -> Checks {
        Checks(Arc::new(Book {
            limits,
            leeway,
            entries: Mutex::new(HashMap::new()),
        }))
    }

    pub fn from_config(config: &Config) -> Checks {
        Checks::new(Limits::from_config(config), config.token_leeway)
    }

    pub fn enter(&self, caller: &Caller, wall: SystemTime, now: Instant) -> Check {
        let book = &self.0;
        let mut entries = lock(&book.entries);
        entries
            .entry(caller.jti)
            .or_insert_with(|| {
                let life = caller
                    .expires_at
                    .checked_add(book.leeway + KEPT_AFTER_TOKEN)
                    .and_then(|ends| ends.duration_since(wall).ok())
                    .unwrap_or(Duration::ZERO)
                    .min(LONGEST_LIFE);
                Check(Arc::new(Entry {
                    limits: book.limits,
                    started_at: OffsetDateTime::from(wall),
                    ends: now + life,
                    usage: Mutex::new(Usage::default()),
                }))
            })
            .clone()
    }

    pub fn sweep(&self, now: Instant) -> usize {
        let mut entries = lock(&self.0.entries);
        entries.retain(|_, check| check.0.ends > now);
        let left = entries.len();
        if entries.capacity() > left.saturating_mul(4).max(MIN_CAPACITY) {
            entries.shrink_to(left.saturating_mul(2));
        }
        left
    }

    pub fn len(&self) -> usize {
        lock(&self.0.entries).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Check {
    pub fn start(&self, direction: Direction, length: Option<u64>) -> Result<Place, Response> {
        let entry = &self.0;
        let mut usage = lock(&entry.usage);
        if entry
            .limits
            .transfers
            .is_some_and(|max| usage.transfers >= max)
        {
            return Err(limit_reached());
        }
        let reserved = length.unwrap_or(0);
        let limit = entry.limits.bytes(direction);
        let bytes = usage.bytes(direction);
        if limit.is_some_and(|max| bytes.held.saturating_add(reserved) > max) {
            return Err(limit_reached());
        }
        bytes.held = bytes.held.saturating_add(reserved);
        usage.transfers += 1;
        Ok(Place {
            check: self.clone(),
            direction,
            reserved,
            sent: AtomicU64::new(0),
        })
    }

    pub fn keep_result(&self) -> Result<(), Unclaimed> {
        let mut usage = lock(&self.0.usage);
        match usage.result {
            Taking::Busy => Err(Unclaimed::BeingWritten),
            Taking::Done => Err(Unclaimed::Kept),
            Taking::Open => {
                usage.result = Taking::Done;
                Ok(())
            }
        }
    }

    pub fn claim_result(&self) -> Result<Claim, Unclaimed> {
        let mut usage = lock(&self.0.usage);
        match usage.result {
            Taking::Busy => Err(Unclaimed::BeingWritten),
            Taking::Done => Err(Unclaimed::Kept),
            Taking::Open => {
                usage.result = Taking::Busy;
                Ok(Claim {
                    check: self.clone(),
                    finished: false,
                })
            }
        }
    }

    pub fn started_at(&self) -> OffsetDateTime {
        self.0.started_at
    }

    pub fn moved(&self) -> Moved {
        let usage = lock(&self.0.usage);
        Moved {
            download: usage.download.moved,
            upload: usage.upload.moved,
        }
    }
}

impl Usage {
    fn bytes(&mut self, direction: Direction) -> &mut Bytes {
        match direction {
            Direction::Download => &mut self.download,
            Direction::Upload => &mut self.upload,
        }
    }
}

impl Place {
    pub fn moved(&self, count: u64) -> bool {
        let entry = &self.check.0;
        let mut usage = lock(&entry.usage);
        let sent = self.sent.load(Ordering::Relaxed);
        let now_sent = sent.saturating_add(count);
        self.sent.store(now_sent, Ordering::Relaxed);
        let beyond = now_sent.saturating_sub(sent.max(self.reserved));
        let bytes = usage.bytes(self.direction);
        bytes.moved = bytes.moved.saturating_add(count);
        bytes.held = bytes.held.saturating_add(beyond);
        entry
            .limits
            .bytes(self.direction)
            .is_none_or(|max| bytes.held <= max)
    }
}

impl Claim {
    pub fn finish(mut self, stored: bool) {
        self.finished = true;
        lock(&self.check.0.usage).result = if stored { Taking::Done } else { Taking::Open };
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if !self.finished {
            lock(&self.check.0.usage).result = Taking::Open;
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let unsent = self.reserved.saturating_sub(*self.sent.get_mut());
        let mut usage = lock(&self.check.0.usage);
        let bytes = usage.bytes(self.direction);
        bytes.held = bytes.held.saturating_sub(unsent);
        usage.transfers = usage.transfers.saturating_sub(1);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn limit_reached() -> Response {
    answer::error(
        StatusCode::TOO_MANY_REQUESTS,
        "limit_reached",
        "This check has moved as much as it may. Ask for a new token to start another check.",
    )
}

pub async fn enter(State(checks): State<Checks>, mut request: Request, next: Next) -> Response {
    let caller = request.extensions().get::<Caller>().cloned();
    if let Some(caller) = caller {
        let check = checks.enter(&caller, SystemTime::now(), Instant::now());
        if let Some(call) = request.extensions().get::<Call>() {
            call.test_id(caller.jti);
        }
        request.extensions_mut().insert(check);
    }
    next.run(request).await
}

pub async fn keep_swept(checks: Checks) {
    let mut ticks = tokio::time::interval(SWEEP_PERIOD);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        checks.sweep(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::time::UNIX_EPOCH;

    use super::*;

    const WALL: u64 = 1_800_000_000;

    impl Check {
        fn held(&self, direction: Direction) -> u64 {
            lock(&self.0.usage).bytes(direction).held
        }

        fn transfers(&self) -> usize {
            lock(&self.0.usage).transfers
        }
    }

    fn wall() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(WALL)
    }

    fn caller(seed: u128) -> Caller {
        Caller {
            jti: Uuid::from_u128(seed),
            iss: "brand-a".to_string(),
            sub: Some("100200300".to_string()),
            expires_at: wall() + Duration::from_secs(300),
        }
    }

    fn checks(limits: Limits) -> Checks {
        Checks::new(limits, Duration::from_secs(10))
    }

    fn bytes_limit(download: u64, upload: u64) -> Limits {
        Limits {
            download_bytes: Some(download),
            upload_bytes: Some(upload),
            transfers: None,
        }
    }

    fn status(result: Result<Place, Response>) -> StatusCode {
        match result {
            Ok(_) => StatusCode::OK,
            Err(refused) => refused.status(),
        }
    }

    #[tokio::test]
    async fn two_calls_at_the_same_moment_never_pass_the_limit_together() {
        for _ in 0..200 {
            let check = checks(bytes_limit(100, 100)).enter(&caller(1), wall(), Instant::now());
            let gate = Arc::new(Barrier::new(8));
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    let check = check.clone();
                    let gate = gate.clone();
                    std::thread::spawn(move || {
                        gate.wait();
                        check.start(Direction::Download, Some(60)).ok()
                    })
                })
                .collect();
            let places: Vec<Place> = threads
                .into_iter()
                .filter_map(|thread| thread.join().unwrap())
                .collect();
            assert_eq!(places.len(), 1);
            assert_eq!(check.held(Direction::Download), 60);
            drop(places);
            assert_eq!(check.held(Direction::Download), 0);
            assert_eq!(check.transfers(), 0);
        }
    }

    #[tokio::test]
    async fn a_refusal_answers_429_limit_reached_without_retry_after() {
        let check = checks(bytes_limit(10, 10)).enter(&caller(1), wall(), Instant::now());
        let refused = check.start(Direction::Download, Some(11)).unwrap_err();
        assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(!refused.headers().contains_key("retry-after"));
        let body = http_body_util::BodyExt::collect(refused.into_body())
            .await
            .unwrap()
            .to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"]["code"], "limit_reached");
    }

    #[tokio::test]
    async fn a_cut_download_gives_back_what_it_did_not_send() {
        let check = checks(bytes_limit(100, 100)).enter(&caller(1), wall(), Instant::now());
        let place = check.start(Direction::Download, Some(60)).unwrap();
        assert!(place.moved(15));
        assert!(place.moved(5));
        assert_eq!(
            status(check.start(Direction::Download, Some(41))),
            StatusCode::TOO_MANY_REQUESTS
        );
        drop(place);
        assert_eq!(check.held(Direction::Download), 20);
        assert_eq!(check.moved().download, 20);
        let rest = check.start(Direction::Download, Some(80)).unwrap();
        assert_eq!(
            status(check.start(Direction::Download, Some(1))),
            StatusCode::TOO_MANY_REQUESTS
        );
        drop(rest);
        assert_eq!(check.held(Direction::Download), 20);
    }

    #[tokio::test]
    async fn a_finished_download_keeps_all_it_sent() {
        let check = checks(bytes_limit(100, 100)).enter(&caller(1), wall(), Instant::now());
        let place = check.start(Direction::Download, Some(60)).unwrap();
        assert!(place.moved(60));
        drop(place);
        assert_eq!(check.held(Direction::Download), 60);
        assert_eq!(
            check.moved(),
            Moved {
                download: 60,
                upload: 0
            }
        );
    }

    #[tokio::test]
    async fn the_transfers_at_once_are_limited() {
        let limits = Limits {
            transfers: Some(2),
            ..Limits::default()
        };
        let check = checks(limits).enter(&caller(1), wall(), Instant::now());
        let first = check.start(Direction::Download, Some(1)).unwrap();
        let second = check.start(Direction::Upload, None).unwrap();
        assert_eq!(
            status(check.start(Direction::Download, Some(1))),
            StatusCode::TOO_MANY_REQUESTS
        );
        assert_eq!(check.transfers(), 2);
        drop(first);
        let third = check.start(Direction::Upload, Some(1)).unwrap();
        drop((second, third));
        assert_eq!(check.transfers(), 0);
    }

    #[tokio::test]
    async fn a_refused_call_reserves_nothing() {
        let limits = Limits {
            download_bytes: Some(100),
            upload_bytes: None,
            transfers: Some(1),
        };
        let check = checks(limits).enter(&caller(1), wall(), Instant::now());
        assert!(check.start(Direction::Download, Some(101)).is_err());
        assert_eq!(check.held(Direction::Download), 0);
        assert_eq!(check.transfers(), 0);
        let place = check.start(Direction::Download, Some(100)).unwrap();
        assert!(check.start(Direction::Upload, Some(1)).is_err());
        assert_eq!(check.held(Direction::Upload), 0);
        drop(place);
    }

    #[tokio::test]
    async fn an_upload_without_a_length_is_counted_as_it_arrives() {
        let check = checks(bytes_limit(100, 100)).enter(&caller(1), wall(), Instant::now());
        let place = check.start(Direction::Upload, None).unwrap();
        assert!(place.moved(60));
        assert!(place.moved(40));
        assert_eq!(check.held(Direction::Upload), 100);
        assert!(!place.moved(1));
        drop(place);
        assert_eq!(check.held(Direction::Upload), 101);
        assert_eq!(check.moved().upload, 101);
        assert!(check.start(Direction::Upload, Some(0)).is_err());
    }

    #[tokio::test]
    async fn bytes_past_a_reservation_are_counted_as_they_arrive() {
        let check = checks(bytes_limit(100, 100)).enter(&caller(1), wall(), Instant::now());
        let place = check.start(Direction::Upload, Some(50)).unwrap();
        assert!(place.moved(50));
        assert!(place.moved(50));
        assert_eq!(check.held(Direction::Upload), 100);
        assert!(!place.moved(1));
        drop(place);
        assert_eq!(check.held(Direction::Upload), 101);
    }

    #[tokio::test]
    async fn no_limit_counts_the_bytes_all_the_same() {
        let check = checks(Limits::default()).enter(&caller(1), wall(), Instant::now());
        let places: Vec<Place> = (0..100)
            .map(|_| {
                check
                    .start(Direction::Download, Some(u64::MAX / 2))
                    .unwrap()
            })
            .collect();
        for place in &places {
            assert!(place.moved(1000));
        }
        drop(places);
        assert_eq!(check.moved().download, 100_000);
    }

    #[tokio::test]
    async fn another_token_is_another_check() {
        let checks = checks(bytes_limit(100, 100));
        let first = checks.enter(&caller(1), wall(), Instant::now());
        let _held = first.start(Direction::Download, Some(100)).unwrap();
        assert!(first.start(Direction::Download, Some(1)).is_err());
        let second = checks.enter(&caller(2), wall(), Instant::now());
        assert!(second.start(Direction::Download, Some(100)).is_ok());
        let again = checks.enter(&caller(1), wall(), Instant::now());
        assert!(again.start(Direction::Download, Some(1)).is_err());
        assert_eq!(checks.len(), 2);
    }

    #[tokio::test]
    async fn the_first_call_sets_the_start_of_the_check() {
        let checks = checks(Limits::default());
        let first = checks.enter(&caller(1), wall(), Instant::now());
        let later = checks.enter(&caller(1), wall() + Duration::from_secs(30), Instant::now());
        assert_eq!(first.started_at(), later.started_at());
        assert_eq!(
            first.started_at().unix_timestamp(),
            i64::try_from(WALL).unwrap()
        );
    }

    #[tokio::test]
    async fn only_the_first_result_of_a_check_is_taken() {
        let checks = checks(Limits::default());
        let check = checks.enter(&caller(1), wall(), Instant::now());
        let claim = check.claim_result().unwrap();
        assert_eq!(check.claim_result().unwrap_err(), Unclaimed::BeingWritten);
        claim.finish(true);
        assert_eq!(check.claim_result().unwrap_err(), Unclaimed::Kept);
        assert_eq!(
            checks
                .enter(&caller(1), wall(), Instant::now())
                .claim_result()
                .unwrap_err(),
            Unclaimed::Kept
        );
        assert!(
            checks
                .enter(&caller(2), wall(), Instant::now())
                .claim_result()
                .is_ok()
        );
    }

    #[tokio::test]
    async fn a_result_kept_without_a_write_is_kept_at_once() {
        let check = checks(Limits::default()).enter(&caller(1), wall(), Instant::now());
        check.keep_result().unwrap();
        assert_eq!(check.keep_result().unwrap_err(), Unclaimed::Kept);
        assert_eq!(check.claim_result().unwrap_err(), Unclaimed::Kept);
        let other = checks(Limits::default()).enter(&caller(2), wall(), Instant::now());
        let claim = other.claim_result().unwrap();
        assert_eq!(other.keep_result().unwrap_err(), Unclaimed::BeingWritten);
        drop(claim);
        other.keep_result().unwrap();
    }

    #[tokio::test]
    async fn a_result_that_was_not_stored_frees_the_check() {
        let check = checks(Limits::default()).enter(&caller(1), wall(), Instant::now());
        check.claim_result().unwrap().finish(false);
        let again = check.claim_result().unwrap();
        assert_eq!(check.claim_result().unwrap_err(), Unclaimed::BeingWritten);
        drop(again);
        let last = check.claim_result().unwrap();
        last.finish(true);
        assert_eq!(check.claim_result().unwrap_err(), Unclaimed::Kept);
    }

    #[tokio::test]
    async fn results_at_the_same_moment_are_taken_once() {
        for _ in 0..200 {
            let check = checks(Limits::default()).enter(&caller(1), wall(), Instant::now());
            let gate = Arc::new(Barrier::new(8));
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    let check = check.clone();
                    let gate = gate.clone();
                    std::thread::spawn(move || {
                        gate.wait();
                        check.claim_result()
                    })
                })
                .collect();
            let claims: Vec<Claim> = threads
                .into_iter()
                .filter_map(|thread| thread.join().unwrap().ok())
                .collect();
            assert_eq!(claims.len(), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_entry_is_dropped_60_seconds_after_the_end_of_its_token() {
        let checks = checks(Limits::default());
        checks.enter(&caller(1), wall(), Instant::now());
        let mut later = caller(2);
        later.expires_at = wall() + Duration::from_secs(500);
        checks.enter(&later, wall(), Instant::now());
        tokio::time::advance(Duration::from_secs(369)).await;
        assert_eq!(checks.sweep(Instant::now()), 2);
        tokio::time::advance(Duration::from_secs(2)).await;
        assert_eq!(checks.sweep(Instant::now()), 1);
        tokio::time::advance(Duration::from_secs(200)).await;
        assert_eq!(checks.sweep(Instant::now()), 0);
        assert!(checks.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn the_room_of_swept_entries_is_given_back() {
        let checks = checks(Limits::default());
        for seed in 0..20_000 {
            checks.enter(&caller(seed), wall(), Instant::now());
        }
        let peak = lock(&checks.0.entries).capacity();
        assert!(peak >= 20_000);
        tokio::time::advance(Duration::from_secs(371)).await;
        assert_eq!(checks.sweep(Instant::now()), 0);
        assert!(lock(&checks.0.entries).capacity() < MIN_CAPACITY * 2);
    }

    #[tokio::test(start_paused = true)]
    async fn the_sweep_runs_on_its_own() {
        let checks = checks(Limits::default());
        checks.enter(&caller(1), wall(), Instant::now());
        let sweeping = tokio::spawn(keep_swept(checks.clone()));
        tokio::time::sleep(Duration::from_secs(360)).await;
        assert_eq!(checks.len(), 1);
        tokio::time::sleep(Duration::from_secs(25)).await;
        assert!(checks.is_empty());
        sweeping.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn an_entry_made_after_its_time_is_swept_at_once() {
        let checks = checks(Limits::default());
        checks.enter(
            &caller(1),
            wall() + Duration::from_secs(400),
            Instant::now(),
        );
        assert_eq!(checks.sweep(Instant::now()), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_token_that_ends_far_away_keeps_its_entry_without_overflow() {
        let checks = checks(Limits::default());
        let mut far = caller(1);
        far.expires_at = UNIX_EPOCH + Duration::from_secs(253_402_300_799);
        checks.enter(&far, wall(), Instant::now());
        tokio::time::advance(Duration::from_secs(86_400)).await;
        assert_eq!(checks.sweep(Instant::now()), 1);
    }
}
