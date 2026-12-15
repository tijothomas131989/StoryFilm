//! One heavy job at a time: the speed test, making a film, or painting a
//! picture. Each needs most of the phone's memory or all its fast cores,
//! and only one AI model may be in memory at a time.

use std::sync::{Mutex, MutexGuard};

static BUSY: Mutex<Option<&'static str>> = Mutex::new(None);

fn slot() -> MutexGuard<'static, Option<&'static str>> {
    BUSY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Held while a heavy job runs; dropping it frees the slot.
#[derive(Debug)]
pub struct Claim(());

impl Drop for Claim {
    fn drop(&mut self) {
        *slot() = None;
    }
}

/// Takes the slot for `what` ("a film is being made"),
/// or says in plain words what is running.
pub fn claim(what: &'static str) -> Result<Claim, String> {
    let mut s = slot();
    match *s {
        Some(other) => Err(format!(
            "Please wait: {other}. One thing at a time keeps the phone fast."
        )),
        None => {
            *s = Some(what);
            Ok(Claim(()))
        }
    }
}

/// What runs now, in words ("a film is being made").
pub fn current() -> Option<&'static str> {
    *slot()
}

/// Tests that start the film or the painter share this lock, because
/// those use the one slot.
#[cfg(test)]
pub static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_at_a_time() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let a = claim("a film is being made").unwrap();
        let e = claim("a picture is being painted").unwrap_err();
        assert!(e.contains("a film is being made"), "{e}");
        drop(a);
        let _b = claim("a picture is being painted").unwrap();
    }
}
