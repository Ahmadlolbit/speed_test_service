use std::sync::Arc;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::answer;

use super::stall::Watchdog;

#[derive(Clone, Debug)]
pub struct Transfers {
    places: Option<Arc<Semaphore>>,
}

#[derive(Debug)]
pub struct Transfer {
    _place: Option<OwnedSemaphorePermit>,
    _watchdog: Option<Watchdog>,
}

impl Transfers {
    pub fn new(max_transfers: Option<usize>) -> Transfers {
        Transfers {
            places: max_transfers
                .map(|max| Arc::new(Semaphore::new(max.min(Semaphore::MAX_PERMITS)))),
        }
    }

    pub fn begin(&self, watchdog: Option<Watchdog>) -> Result<Transfer, Response> {
        let place = match &self.places {
            None => None,
            Some(places) => match places.clone().try_acquire_owned() {
                Ok(place) => Some(place),
                Err(_) => return Err(server_full()),
            },
        };
        Ok(Transfer {
            _place: place,
            _watchdog: watchdog,
        })
    }
}

impl Transfer {
    pub fn moved(&self, _bytes: u64) {}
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

    #[test]
    fn a_place_is_held_until_the_transfer_ends() {
        let transfers = Transfers::new(Some(2));
        let first = transfers.begin(None).unwrap();
        let second = transfers.begin(None).unwrap();
        let refused = transfers.begin(None).unwrap_err();
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(refused.headers()[header::RETRY_AFTER], "1");
        drop(first);
        let third = transfers.begin(None).unwrap();
        drop((second, third));
    }

    #[test]
    fn no_limit_takes_every_transfer() {
        let transfers = Transfers::new(None);
        let running: Vec<Transfer> = (0..1000).map(|_| transfers.begin(None).unwrap()).collect();
        assert_eq!(running.len(), 1000);
    }

    #[test]
    fn a_huge_limit_is_cut_to_what_a_semaphore_holds() {
        let transfers = Transfers::new(Some(usize::MAX));
        assert!(transfers.begin(None).is_ok());
    }
}
