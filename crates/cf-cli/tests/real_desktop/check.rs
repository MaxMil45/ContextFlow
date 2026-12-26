//! Is every window back exactly once, on its screen, in its place?

use crate::desk::{Seen, State};
use cf_core::Rect;

/// How far any edge may be from where it was, in pixels at 100% scale. Set
/// before the first run, and not to be raised to make a run pass.
///
/// On the same screen nothing has to be converted, so 0 is expected. 2 leaves
/// room for one rounding of a position and one of a size where the display is
/// scaled. It is less than anyone can see, and far below the 8 px invisible
/// window border, the likeliest real mistake.
const TOLERANCE_PX: f64 = 2.0;

pub fn tolerance(dpi: u32) -> i32 {
    (TOLERANCE_PX * f64::from(dpi) / 96.0).ceil() as i32
}

pub struct Verdict {
    pub expected: usize,
    pub found: usize,
    /// Largest distance of any edge of a window that came back.
    pub worst_px: i32,
    pub problems: Vec<String>,
}

impl Verdict {
    pub fn passed(&self) -> bool {
        self.problems.is_empty()
    }
}

fn off_by(a: &Rect, b: &Rect) -> i32 {
    [
        a.x - b.x,
        a.y - b.y,
        a.right() - b.right(),
        a.bottom() - b.bottom(),
    ]
    .into_iter()
    .map(i32::abs)
    .max()
    .unwrap_or(0)
}

/// Compare the windows open now with the ones that were saved.
pub fn compare(saved: &[Seen], now: &[Seen], tolerance: i32) -> Verdict {
    let mut problems = Vec::new();
    let mut worst_px = 0;
    for s in saved {
        let same: Vec<&Seen> = now
            .iter()
            .filter(|n| n.identity() == s.identity())
            .collect();
        let [n] = same[..] else {
            problems.push(format!("'{}': {} open, expected 1", s.title, same.len()));
            continue;
        };
        if n.state != s.state {
            problems.push(format!("'{}': {:?}, was {:?}", s.title, n.state, s.state));
        }
        if n.screen != s.screen {
            problems.push(format!("'{}': on {}, was {}", s.title, n.screen, s.screen));
        }
        // Where it is, and where it goes back to when it is no longer
        // maximized or minimized. A minimized window has no real place.
        let mut off = off_by(&n.normal, &s.normal);
        if s.state != State::Minimized {
            off = off.max(off_by(&n.rect, &s.rect));
        }
        worst_px = worst_px.max(off);
        if off > tolerance {
            problems.push(format!(
                "'{}': {off} px off (allowed {tolerance}): {:?}, was {:?}",
                s.title, n.rect, s.rect
            ));
        }
    }
    for n in now {
        if !saved.iter().any(|s| s.identity() == n.identity()) {
            problems.push(format!("'{}' of {} was never saved", n.title, n.app));
        }
    }
    Verdict {
        expected: saved.len(),
        found: now.len(),
        worst_px,
        problems,
    }
}
