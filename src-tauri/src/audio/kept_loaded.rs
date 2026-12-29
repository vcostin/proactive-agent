//! Keeps something expensive to load, such as a speech model, in memory while it is in use.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Result};

type Load<M> = Arc<dyn Fn() -> Result<M> + Send + Sync>;

/// Loaded on first use, and released after `idle` without use. Work runs one at a time, on a
/// thread where it may block.
pub struct KeptLoaded<M> {
    load: Load<M>,
    idle: Duration,
    slot: Arc<Mutex<Slot<M>>>,
}

struct Slot<M> {
    model: Option<M>,
    uses: u64,
}

/// Tells work under way that nobody waits for the result any more.
#[derive(Clone, Default)]
pub struct Cancelled(Arc<AtomicBool>);

impl Cancelled {
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

struct CancelOnDrop(Cancelled);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0 .0.store(true, Ordering::Relaxed);
    }
}

impl<M: Send + 'static> KeptLoaded<M> {
    pub fn new(idle: Duration, load: impl Fn() -> Result<M> + Send + Sync + 'static) -> Self {
        Self { load: Arc::new(load), idle, slot: Arc::new(Mutex::new(Slot { model: None, uses: 0 })) }
    }

    /// Dropping the future sets [`Cancelled`]. Long work should look at it between steps.
    pub async fn run<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut M, &Cancelled) -> Result<R> + Send + 'static,
    ) -> Result<R> {
        let cancelled = Cancelled::default();
        let _cancel = CancelOnDrop(cancelled.clone());
        let (slot, load, idle) = (self.slot.clone(), self.load.clone(), self.idle);
        tokio::task::spawn_blocking(move || {
            let mut held = slot.lock().unwrap_or_else(|e| e.into_inner());
            if cancelled.is_set() {
                bail!("no longer needed");
            }
            // Taken out, so that after a panic it is loaded afresh.
            let mut model = match held.model.take() {
                Some(model) => model,
                None => load()?,
            };
            let result = work(&mut model, &cancelled);
            held.model = Some(model);
            held.uses += 1;
            let uses = held.uses;
            drop(held);
            tokio::spawn(async move {
                tokio::time::sleep(idle).await;
                // Locked means in use, and that use starts its own wait.
                if let Ok(mut held) = slot.try_lock() {
                    if held.uses == uses {
                        held.model = None;
                    }
                }
            });
            result
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn counting(idle: Duration) -> (KeptLoaded<Arc<()>>, Arc<AtomicUsize>, std::sync::Weak<()>) {
        let model = Arc::new(());
        let weak = Arc::downgrade(&model);
        let loads = Arc::new(AtomicUsize::new(0));
        let counter = loads.clone();
        let kept = KeptLoaded::new(idle, move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(model.clone())
        });
        (kept, loads, weak)
    }

    #[tokio::test]
    async fn loaded_once_and_released_when_idle() {
        let (kept, loads, model) = counting(Duration::from_millis(150));
        for n in 0..3 {
            assert_eq!(kept.run(move |_, _| Ok(n)).await.unwrap(), n);
        }
        assert_eq!((loads.load(Ordering::SeqCst), model.strong_count()), (1, 2));
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(model.strong_count(), 1, "released");
        kept.run(|_, _| Ok(())).await.unwrap();
        assert_eq!(loads.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn dropping_the_future_ends_the_work_and_a_panic_is_survived() {
        let (kept, loads, _) = counting(Duration::from_secs(60));
        let ended = Arc::new(AtomicBool::new(false));
        let seen = ended.clone();
        let endless = kept.run(move |_, cancelled| {
            while !cancelled.is_set() {
                std::thread::sleep(Duration::from_millis(1));
            }
            seen.store(true, Ordering::SeqCst);
            Ok(())
        });
        assert!(tokio::time::timeout(Duration::from_millis(30), endless).await.is_err());
        // Waits for the thread, so the endless work has really ended.
        kept.run(|_, _| Ok(())).await.unwrap();
        assert!(ended.load(Ordering::SeqCst));

        assert!(kept.run(|_, _| -> Result<()> { panic!("bad input") }).await.is_err());
        kept.run(|_, _| Ok(())).await.unwrap();
        assert_eq!(loads.load(Ordering::SeqCst), 2);
    }
}
