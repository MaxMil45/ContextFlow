//! Ending a restore early, when all that is left is to wait for windows that
//! may never come (a program that ignores a second start, say).

use std::sync::atomic::{AtomicBool, Ordering};

/// A window, or several, that a restore is waiting for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingFor {
    pub application_id: String,
    /// The window titles, ready to show.
    pub windows: String,
}

type Listener = Box<dyn Fn(&[WaitingFor]) + Send + Sync>;

/// Shared by a restore and whoever can end it early: the restore says what it
/// is waiting for, and [`FinishEarly::ask`] ends the wait.
pub struct FinishEarly {
    asked: AtomicBool,
    waiting: AtomicBool,
    listener: Listener,
}

impl FinishEarly {
    /// `listener` hears each change in what is waited for; an empty list means
    /// there is nothing to finish without any more.
    pub fn new(listener: impl Fn(&[WaitingFor]) + Send + Sync + 'static) -> Self {
        Self {
            asked: AtomicBool::new(false),
            waiting: AtomicBool::new(false),
            listener: Box::new(listener),
        }
    }

    /// Finish with what is there. Asking again changes nothing.
    pub fn ask(&self) {
        self.asked.store(true, Ordering::SeqCst);
    }

    /// The restore is waiting only for windows that haven't appeared.
    pub fn is_waiting(&self) -> bool {
        self.waiting.load(Ordering::SeqCst)
    }

    pub(crate) fn asked(&self) -> bool {
        self.asked.load(Ordering::SeqCst)
    }

    pub(crate) fn tell(&self, waiting: &[WaitingFor]) {
        self.waiting.store(!waiting.is_empty(), Ordering::SeqCst);
        (self.listener)(waiting);
    }
}

impl std::fmt::Debug for FinishEarly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FinishEarly")
            .field("asked", &self.asked)
            .field("waiting", &self.waiting)
            .finish_non_exhaustive()
    }
}
