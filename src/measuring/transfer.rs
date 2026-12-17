use std::sync::Arc;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::answer;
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
            _running: self.metrics.running(),
            _place: place,
            _watchdog: watchdog,
        })
    }
}

impl Transfer {
    pub fn moved(&self, bytes: u64) {
        self.metrics.moved(self.direction, bytes);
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
        let first = transfers.begin(Direction::Download, None).unwrap();
        let second = transfers.begin(Direction::Upload, None).unwrap();
        let refused = transfers.begin(Direction::Download, None).unwrap_err();
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(refused.headers()[header::RETRY_AFTER], "1");
        assert_eq!(running(&metrics), "speed_test_transfers 2");
        drop(first);
        assert_eq!(running(&metrics), "speed_test_transfers 1");
        let third = transfers.begin(Direction::Download, None).unwrap();
        drop((second, third));
        assert_eq!(running(&metrics), "speed_test_transfers 0");
    }

    #[test]
    fn no_limit_takes_every_transfer() {
        let transfers = Transfers::new(None, Metrics::new());
        let running: Vec<Transfer> = (0..1000)
            .map(|_| transfers.begin(Direction::Upload, None).unwrap())
            .collect();
        assert_eq!(running.len(), 1000);
    }

    #[test]
    fn a_huge_limit_is_cut_to_what_a_semaphore_holds() {
        let transfers = Transfers::new(Some(usize::MAX), Metrics::new());
        assert!(transfers.begin(Direction::Download, None).is_ok());
    }

    #[test]
    fn the_bytes_of_a_transfer_are_counted_by_its_direction() {
        let metrics = Metrics::new();
        let transfers = Transfers::new(None, metrics.clone());
        let download = transfers.begin(Direction::Download, None).unwrap();
        download.moved(100);
        download.moved(28);
        transfers.begin(Direction::Upload, None).unwrap().moved(5);
        let text = metrics.text().unwrap();
        assert!(text.contains("speed_test_bytes_total{direction=\"download\"} 128\n"));
        assert!(text.contains("speed_test_bytes_total{direction=\"upload\"} 5\n"));
    }
}
