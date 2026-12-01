//! Which open window belongs to which saved window.
//!
//! An app that is already running (or has just started) has some windows open,
//! and the snapshot has some saved windows for it. Each saved window needs one
//! open window to be moved to its place. Two things say which:
//!
//! 1. **The title.** A saved window and an open one with the same title belong
//!    together.
//! 2. **Where it is now.** Several windows can have the same title (two
//!    terminals, two documents called "Untitled"), and a title can change (an
//!    unsaved-file marker, a new tab). Then the open window nearest to the
//!    saved position is taken, so windows that are already roughly in place
//!    keep their places instead of swapping with their twin.
//!
//! Without this, a tie was broken by stacking order, which changes every time
//! the user clicks another window.

use cf_core::Rect;

/// How far apart two rectangles are: the sum of how far each edge is from the
/// other's, in pixels. Zero for identical rectangles.
fn distance(a: &Rect, b: &Rect) -> i64 {
    let d = |p: i32, q: i32| i64::from(p).abs_diff(i64::from(q)) as i64;
    d(a.x, b.x) + d(a.y, b.y) + d(a.right(), b.right()) + d(a.bottom(), b.bottom())
}

/// Pair saved windows with open ones: `(saved index, open index)`, each used at
/// most once, sorted by saved index.
///
/// First every saved window gets an open window with the same title, the
/// nearest first (the closest pairs are settled before the others, so two
/// twins can't take each other's places). Then saved windows without a title
/// match take the nearest of the open windows that are left. The same input
/// always gives the same pairs.
pub(crate) fn pair(saved: &[(&str, Rect)], open: &[(&str, Rect)]) -> Vec<(usize, usize)> {
    let mut taken_saved = vec![false; saved.len()];
    let mut taken_open = vec![false; open.len()];
    let mut pairs: Vec<(usize, usize)> = Vec::new();

    for same_title in [true, false] {
        let mut candidates: Vec<(i64, usize, usize)> = Vec::new();
        for (s, (s_title, s_rect)) in saved.iter().enumerate().filter(|(s, _)| !taken_saved[*s]) {
            for (o, (o_title, o_rect)) in open.iter().enumerate().filter(|(o, _)| !taken_open[*o]) {
                if !same_title || s_title == o_title {
                    candidates.push((distance(s_rect, o_rect), s, o));
                }
            }
        }
        // Nearest first; ties by order, so the result never depends on luck.
        candidates.sort_unstable();
        for (_, s, o) in candidates {
            if !taken_saved[s] && !taken_open[o] {
                taken_saved[s] = true;
                taken_open[o] = true;
                pairs.push((s, o));
            }
        }
    }
    pairs.sort_unstable();
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    #[test]
    fn twins_keep_their_places_whatever_the_stacking_order() {
        // Two windows called "Terminal", saved left and right. Now they are
        // listed the other way round (the right one is in front).
        let saved = [
            ("Terminal", r(0, 0, 900, 800)),
            ("Terminal", r(1000, 0, 900, 800)),
        ];
        let open = [
            ("Terminal", r(1010, 5, 900, 800)),
            ("Terminal", r(5, 0, 900, 800)),
        ];
        assert_eq!(pair(&saved, &open), [(0, 1), (1, 0)]);
    }

    #[test]
    fn the_title_decides_before_the_position() {
        // The saved "Docs" window is nearest to the open "Mail" window, but
        // titles that match win.
        let saved = [("Docs", r(0, 0, 800, 600)), ("Mail", r(900, 0, 800, 600))];
        let open = [("Mail", r(10, 0, 800, 600)), ("Docs", r(880, 0, 800, 600))];
        assert_eq!(pair(&saved, &open), [(0, 1), (1, 0)]);
    }

    #[test]
    fn a_changed_title_falls_back_to_the_nearest_window() {
        let saved = [
            ("main.rs - Code", r(0, 0, 900, 800)),
            ("notes - Code", r(1000, 0, 900, 800)),
        ];
        // Both titles changed (an unsaved marker): the windows are matched by place.
        let open = [
            ("● notes - Code", r(1000, 0, 900, 800)),
            ("● main.rs - Code", r(0, 0, 900, 800)),
        ];
        assert_eq!(pair(&saved, &open), [(0, 1), (1, 0)]);
    }

    #[test]
    fn a_mix_of_matching_and_changed_titles() {
        let saved = [
            ("A", r(0, 0, 500, 500)),
            ("B", r(600, 0, 500, 500)),
            ("C", r(1200, 0, 500, 500)),
        ];
        // A is unchanged, B was renamed, C was renamed.
        let open = [
            ("C2", r(1190, 0, 500, 500)),
            ("A", r(0, 0, 500, 500)),
            ("B2", r(590, 0, 500, 500)),
        ];
        assert_eq!(pair(&saved, &open), [(0, 1), (1, 2), (2, 0)]);
    }

    #[test]
    fn fewer_open_windows_than_saved_leaves_the_farthest_unpaired() {
        let saved = [("T", r(0, 0, 500, 500)), ("T", r(1000, 0, 500, 500))];
        let open = [("T", r(980, 0, 500, 500))];
        assert_eq!(pair(&saved, &open), [(1, 0)]);
        // And more open windows than saved: the extra one is left alone.
        let open = [
            ("T", r(980, 0, 500, 500)),
            ("T", r(2000, 0, 500, 500)),
            ("T", r(5, 0, 500, 500)),
        ];
        assert_eq!(pair(&saved, &open), [(0, 2), (1, 0)]);
    }

    #[test]
    fn nothing_saved_or_nothing_open_gives_no_pairs() {
        assert!(pair(&[], &[("T", r(0, 0, 1, 1))]).is_empty());
        assert!(pair(&[("T", r(0, 0, 1, 1))], &[]).is_empty());
    }

    #[test]
    fn equal_distances_are_settled_by_order_every_time() {
        let saved = [("T", r(0, 0, 100, 100)), ("T", r(0, 0, 100, 100))];
        let open = [("T", r(0, 0, 100, 100)), ("T", r(0, 0, 100, 100))];
        assert_eq!(pair(&saved, &open), [(0, 0), (1, 1)]);
        assert_eq!(pair(&saved, &open), pair(&saved, &open));
    }
}
