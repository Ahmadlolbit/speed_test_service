use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::server::Wire;

#[derive(Debug)]
pub struct Watchdog {
    _done: oneshot::Sender<()>,
}

impl Watchdog {
    pub fn start(timeout: Option<Duration>, wire: Option<Wire>) -> Option<Watchdog> {
        let (timeout, wire) = (timeout?, wire?);
        let started = Instant::now();
        let (done, mut finished) = oneshot::channel::<()>();
        tokio::spawn(async move {
            loop {
                let last_move = wire.last_write().max(started);
                let Some(deadline) = last_move.checked_add(timeout) else {
                    return;
                };
                tokio::select! {
                    _ = &mut finished => return,
                    () = tokio::time::sleep_until(deadline) => {
                        if wire.last_write().max(started) <= last_move {
                            wire.cut();
                            return;
                        }
                    }
                }
            }
        });
        Some(Watchdog { _done: done })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn cut_within(wire: &Wire, limit: Duration) -> bool {
        tokio::time::timeout(limit, wire.cut_done()).await.is_ok()
    }

    #[tokio::test(start_paused = true)]
    async fn no_byte_taken_for_the_timeout_cuts() {
        let wire = Wire::new();
        let watchdog = Watchdog::start(Some(Duration::from_secs(30)), Some(wire.clone()));
        assert!(watchdog.is_some());
        assert!(!cut_within(&wire, Duration::from_secs(29)).await);
        assert!(cut_within(&wire, Duration::from_secs(2)).await);
    }

    #[tokio::test(start_paused = true)]
    async fn every_byte_written_starts_the_timeout_again() {
        let wire = Wire::new();
        let _watchdog = Watchdog::start(Some(Duration::from_secs(30)), Some(wire.clone())).unwrap();
        for _ in 0..5 {
            assert!(!cut_within(&wire, Duration::from_secs(20)).await);
            wire.wrote();
        }
        assert!(!cut_within(&wire, Duration::from_secs(29)).await);
        assert!(cut_within(&wire, Duration::from_secs(2)).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_write_before_the_transfer_does_not_count_against_it() {
        let wire = Wire::new();
        wire.wrote();
        tokio::time::sleep(Duration::from_secs(100)).await;
        let _watchdog = Watchdog::start(Some(Duration::from_secs(30)), Some(wire.clone())).unwrap();
        assert!(!cut_within(&wire, Duration::from_secs(29)).await);
        assert!(cut_within(&wire, Duration::from_secs(2)).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_finished_transfer_is_never_cut() {
        let wire = Wire::new();
        let watchdog = Watchdog::start(Some(Duration::from_secs(1)), Some(wire.clone()));
        drop(watchdog);
        assert!(!cut_within(&wire, Duration::from_secs(10)).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_timeout_too_large_for_the_clock_never_cuts() {
        let wire = Wire::new();
        let watchdog = Watchdog::start(Some(Duration::MAX), Some(wire.clone()));
        assert!(watchdog.is_some());
        assert!(!cut_within(&wire, Duration::from_secs(3600)).await);
    }

    #[tokio::test]
    async fn no_timeout_or_no_connection_watches_nothing() {
        assert!(Watchdog::start(None, Some(Wire::new())).is_none());
        assert!(Watchdog::start(Some(Duration::from_secs(1)), None).is_none());
    }
}
