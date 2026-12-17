use std::time::Duration;

use serde_json::Value;
use tokio::time::MissedTickBehavior;

use crate::log::Log;

use super::store::Store;

pub const PERIOD: Duration = Duration::from_secs(3600);
pub const RUN_LIMIT: Duration = Duration::from_secs(300);
pub const BATCH_SIZE: u32 = 10_000;

pub async fn keep(store: Store, days: u64, log: Log) {
    repeat(PERIOD, || delete(&store, days, &log)).await;
}

async fn delete(store: &Store, days: u64, log: &Log) {
    match store.delete_older_than(days, BATCH_SIZE, RUN_LIMIT).await {
        Ok(deleted) => log.info(
            "old results deleted",
            &[
                ("deleted", Value::from(deleted)),
                ("older_than_days", Value::from(days)),
            ],
        ),
        Err(unfinished) => log.error(
            "old results not deleted",
            &[
                ("deleted", Value::from(unfinished.deleted)),
                ("older_than_days", Value::from(days)),
                ("error", Value::from(unfinished.error)),
            ],
        ),
    }
}

async fn repeat<F, Work>(period: Duration, mut work: F)
where
    F: FnMut() -> Work,
    Work: Future<Output = ()>,
{
    let mut ticks = tokio::time::interval(period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        work().await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_work_runs_at_start_and_then_every_hour() {
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        let task = tokio::spawn(repeat(PERIOD, move || {
            counted.fetch_add(1, Ordering::SeqCst);
            async {}
        }));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_secs(3598)).await;
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(runs.load(Ordering::SeqCst), 2);
        tokio::time::sleep(Duration::from_secs(2 * 3600)).await;
        assert_eq!(runs.load(Ordering::SeqCst), 4);
        task.abort();
    }
}
