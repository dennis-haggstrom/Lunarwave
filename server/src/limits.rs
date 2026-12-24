//! How much one person can have running at once, so that one account (or
//! someone who got hold of it) can't use up the server for everyone else.
//! Films played as they are don't count. The numbers are well above what a
//! family uses.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::error::ApiError;

/// Something each person can have a few of at the same time.
pub struct AtOnce {
    max: usize,
    now: Mutex<HashMap<i64, usize>>,
    freed: tokio::sync::Notify,
}

/// Films being converted, on the graphics card or the processor.
pub static CONVERSIONS: std::sync::LazyLock<Arc<AtOnce>> = std::sync::LazyLock::new(|| AtOnce::new(3));
/// Channels that go through ffmpeg.
pub static CHANNELS: std::sync::LazyLock<Arc<AtOnce>> = std::sync::LazyLock::new(|| AtOnce::new(4));

/// One of them; given back when dropped.
pub struct Slot {
    of: Arc<AtOnce>,
    person: i64,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut now = self.of.now.lock().unwrap();
        if let Some(n) = now.get_mut(&self.person) {
            *n -= 1;
            if *n == 0 {
                now.remove(&self.person);
            }
        }
        drop(now);
        self.of.freed.notify_waiters();
    }
}

impl AtOnce {
    pub fn new(max: usize) -> Arc<Self> {
        Arc::new(Self { max, now: Mutex::default(), freed: tokio::sync::Notify::new() })
    }

    fn try_take(self: &Arc<Self>, person: i64) -> Option<Slot> {
        let mut now = self.now.lock().unwrap();
        let n = now.entry(person).or_default();
        (*n < self.max).then(|| {
            *n += 1;
            Slot { of: self.clone(), person }
        })
    }

    /// Waits a moment when all are taken: a player that jumps in a film asks
    /// for the new place while the old one is still closing.
    pub async fn take(self: &Arc<Self>, person: i64, what: &str) -> Result<Slot, ApiError> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(s) = self.try_take(person) {
                return Ok(s);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(ApiError::BadRequest(format!(
                    "you already have {} {what} playing. Stop one of them first",
                    self.max
                )));
            }
            let _ = tokio::time::timeout(left.min(Duration::from_millis(250)), self.freed.notified()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_few_each_and_given_back() {
        let a = AtOnce::new(2);
        let one = a.take(1, "films").await.unwrap();
        let _two = a.take(1, "films").await.unwrap();
        // Someone else is not affected.
        let _other = a.take(2, "films").await.unwrap();
        assert!(a.try_take(1).is_none());
        // A jump: the old one closes a little later.
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            drop(one);
        });
        let _three = a.take(1, "films").await.unwrap();
        let e = a.take(1, "films").await.err().unwrap().to_string();
        assert!(e.contains("already have 2 films"), "{e}");
    }
}
