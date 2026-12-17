use std::sync::Arc;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::answer;
use crate::checks::Place;
use crate::metrics::{Direction, Metrics, Running};

use super::stall::Watchdog;

#[derive(Clone, Debug)]
pub struct Transfers {
    places: Option<Arc<Semaphore>>,
    metrics: Metrics,
}

#[derive(Debug)]
pub struct Transfer {
    direction: Direction,
    metrics: Metrics,
    check: Option<Place>,
    _running: Running,
    _place: Option<OwnedSemaphorePermit>,
    _watchdog: Option<Watchdog>,
}

impl Transfers {
    pub fn new(max_transfers: Option<usize>, metrics: Metrics) -> Transfers {
        Transfers {
            places: max_transfers
                .map(|max| Arc::new(Semaphore::new(max.min(Semaphore::MAX_PERMITS)))),
            metrics,
        }
    }

    pub fn begin(
        &self,
        direction: Direction,
        watchdog: Option<Watchdog>,
        check: Option<Place>,
    ) -> Result<Transfer, Response> {
        let place = match &self.places {
            None => None,
            Some(places) => match places.clone().try_acquire_owned() {
                Ok(place) => Some(place),
                Err(_) => return Err(server_full()),
            },
        };
        Ok(Transfer {
            direction,
            metrics: self.metrics.clone(),
            check,
            _running: self.metrics.running(),
            _place: place,
            _watchdog: watchdog,
        })
    }
}

impl Transfer {
    pub fn moved(&self, bytes: u64) -> bool {
        self.metrics.moved(self.direction, bytes);
        self.check.as_ref().is_none_or(|check| check.moved(bytes))
    }
}

fn server_full() -> Response {
    let mut response = answer::error(
        StatusCode::SERVICE_UNAVAILABLE,
        "server_full",
        "The server runs as many transfers as it may. Try again in a second.",
    );
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(metrics: &Metrics) -> String {
        metrics
            .text()
            .unwrap()
            .lines()
            .find(|line| line.starts_with("speed_test_transfers "))
            .unwrap()
            .to_string()
    }

    #[test]
    fn a_place_is_held_until_the_transfer_ends() {
        let metrics = Metrics::new();
        let transfers = Transfers::new(Some(2), metrics.clone());
        let first = transfers.begin(Direction::Download, None, None).unwrap();
        let second = transfers.begin(Direction::Upload, None, None).unwrap();
        let refused = transfers
            .begin(Direction::Download, None, None)
            .unwrap_err();
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(refused.headers()[header::RETRY_AFTER], "1");
        assert_eq!(running(&metrics), "speed_test_transfers 2");
        drop(first);
        assert_eq!(running(&metrics), "speed_test_transfers 1");
        let third = transfers.begin(Direction::Download, None, None).unwrap();
        drop((second, third));
        assert_eq!(running(&metrics), "speed_test_transfers 0");
    }

    #[test]
    fn no_limit_takes_every_transfer() {
        let transfers = Transfers::new(None, Metrics::new());
        let running: Vec<Transfer> = (0..1000)
            .map(|_| transfers.begin(Direction::Upload, None, None).unwrap())
            .collect();
        assert_eq!(running.len(), 1000);
    }

    #[test]
    fn a_huge_limit_is_cut_to_what_a_semaphore_holds() {
        let transfers = Transfers::new(Some(usize::MAX), Metrics::new());
        assert!(transfers.begin(Direction::Download, None, None).is_ok());
    }

    #[test]
    fn a_transfer_the_server_refuses_gives_its_reservation_back() {
        use std::time::{Duration, SystemTime};

        use crate::access::Caller;
        use crate::checks::{Checks, Limits};

        let caller = Caller {
            jti: uuid::Uuid::from_u128(1),
            iss: "brand-a".to_string(),
            sub: None,
            expires_at: SystemTime::now() + Duration::from_secs(300),
        };
        let limits = Limits {
            download_bytes: Some(100),
            upload_bytes: None,
            transfers: None,
        };
        let check = Checks::new(limits, Duration::ZERO).enter(
            &caller,
            SystemTime::now(),
            tokio::time::Instant::now(),
        );
        let transfers = Transfers::new(Some(1), Metrics::new());
        let first = transfers
            .begin(
                Direction::Download,
                None,
                Some(check.start(Direction::Download, Some(60)).unwrap()),
            )
            .unwrap();
        let refused = transfers
            .begin(
                Direction::Download,
                None,
                Some(check.start(Direction::Download, Some(40)).unwrap()),
            )
            .unwrap_err();
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(check.start(Direction::Download, Some(41)).is_err());
        drop(check.start(Direction::Download, Some(40)).unwrap());
        assert!(first.moved(10));
        drop(first);
        assert!(check.start(Direction::Download, Some(91)).is_err());
        assert!(check.start(Direction::Download, Some(90)).is_ok());
    }

    #[test]
    fn the_bytes_of_a_transfer_are_counted_by_its_direction() {
        let metrics = Metrics::new();
        let transfers = Transfers::new(None, metrics.clone());
        let download = transfers.begin(Direction::Download, None, None).unwrap();
        assert!(download.moved(100));
        assert!(download.moved(28));
        assert!(
            transfers
                .begin(Direction::Upload, None, None)
                .unwrap()
                .moved(5)
        );
        let text = metrics.text().unwrap();
        assert!(text.contains("speed_test_bytes_total{direction=\"download\"} 128\n"));
        assert!(text.contains("speed_test_bytes_total{direction=\"upload\"} 5\n"));
    }
}
