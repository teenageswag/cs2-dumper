//! UI-agnostic dump events and cooperative cancellation primitives.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Optional audio cue emitted at major pipeline transitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundCue {
    Start,
    Step,
    Success,
    Failure,
}

/// Structured progress and log events emitted by the dumper library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DumpEvent {
    Banner,
    Section(String),
    Kv {
        key: String,
        value: String,
    },
    Ok(String),
    Warn(String),
    Err(String),
    Progress {
        done: usize,
        total: usize,
        label: String,
    },
    ProgressClear,
    Found {
        name: String,
        addr: u64,
        detail: String,
    },
    NotFound {
        name: String,
        reason: String,
    },
    Divider,
    Done {
        ok: bool,
        msg: String,
    },
    Cue(SoundCue),
}

/// Cooperative cancellation handle shared between UI and background pipeline.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub fn check(&self) -> anyhow::Result<()> {
        if self.is_cancelled() {
            Err(CancelledError.into())
        } else {
            Ok(())
        }
    }
}

/// Error returned when a pipeline run is stopped via [`CancelToken`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CancelledError;

impl fmt::Display for CancelledError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("operation cancelled")
    }
}

impl std::error::Error for CancelledError {}

pub fn is_cancelled_error(err: &anyhow::Error) -> bool {
    err.downcast_ref::<CancelledError>().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_token_propagates_across_clones() {
        let token = CancelToken::new();
        let worker = token.clone();
        assert!(!worker.is_cancelled());
        assert!(worker.check().is_ok());

        token.cancel();
        assert!(worker.is_cancelled());
        let err = worker.check().unwrap_err();
        assert!(is_cancelled_error(&err));
        assert_eq!(err.to_string(), "operation cancelled");
    }

    #[test]
    fn non_cancel_error_is_not_classified_as_cancelled() {
        let err = anyhow::anyhow!("process 'cs2.exe' not found");
        assert!(!is_cancelled_error(&err));
    }
}
