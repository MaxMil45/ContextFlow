//! Pure window-placement calculations used by the restoration engine.
//! Kept free of OS calls so they can be unit-tested exhaustively.

use crate::{MonitorInfo, Rect};

/// The parts of a display setup that make a layout fit: which screens, how
/// big, how they are arranged, and which one is primary.
fn fingerprint(monitors: &[MonitorInfo]) -> Vec<(String, i32, i32, i32, i32, bool)> {
    let mut f: Vec<_> = monitors
        .iter()
        .map(|m| {
            (
                m.id.clone(),
                m.rect.x,
                m.rect.y,
                m.rect.width,
                m.rect.height,
                m.primary,
            )
        })
        .collect();
    f.sort();
    f
}

/// Whether two snapshots were taken with the same screens in the same places.
pub fn same_setup(a: &[MonitorInfo], b: &[MonitorInfo]) -> bool {
    !a.is_empty() && fingerprint(a) == fingerprint(b)
}

impl Rect {
    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.width)
    }

    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.height)
    }

    pub fn intersection_area(&self, other: &Rect) -> i64 {
        let left = i64::from(self.x).max(i64::from(other.x));
        let top = i64::from(self.y).max(i64::from(other.y));
        let right = (i64::from(self.x) + i64::from(self.width))
            .min(i64::from(other.x) + i64::from(other.width));
        let bottom = (i64::from(self.y) + i64::from(self.height))
            .min(i64::from(other.y) + i64::from(other.height));
        let w = (right - left).max(0);
        let h = (bottom - top).max(0);
        w.saturating_mul(h)
    }

    /// Shrink and shift this rectangle so it lies entirely inside `area`.
    pub fn fit_within(&self, area: &Rect) -> Rect {
        if area.width <= 0 || area.height <= 0 {
            return *self;
        }
        let width = self.width.clamp(0, area.width);
        let height = self.height.clamp(0, area.height);
        let max_x = area.x.saturating_add(area.width - width);
        let max_y = area.y.saturating_add(area.height - height);
        Rect {
            x: self.x.clamp(area.x, max_x),
            y: self.y.clamp(area.y, max_y),
            width,
            height,
        }
    }
}

/// Choose the display a saved window should be restored to:
/// 1. the monitor it was saved on, if still connected;
/// 2. otherwise the monitor it overlaps most;
/// 3. otherwise the primary monitor;
/// 4. otherwise any monitor.
pub fn select_monitor<'a>(
    window: &Rect,
    saved_monitor_id: Option<&str>,
    monitors: &'a [MonitorInfo],
) -> Option<&'a MonitorInfo> {
    if let Some(id) = saved_monitor_id {
        if let Some(m) = monitors.iter().find(|m| m.id == id) {
            return Some(m);
        }
    }
    monitors
        .iter()
        .filter(|m| m.rect.intersection_area(window) > 0)
        .max_by_key(|m| m.rect.intersection_area(window))
        .or_else(|| monitors.iter().find(|m| m.primary))
        .or_else(|| monitors.first())
}

/// Where a window saved on one display layout belongs on another, keeping its
/// share of the screen: two windows saved side by side on a large display stay
/// side by side on a small one, instead of both being clamped to the corner.
///
/// Nothing changes when the display the window sat on is still the same size.
/// Otherwise the window's position and size are scaled by the ratio between
/// the work area it was saved on and the one it goes to. The result may still
/// need [`Rect::fit_within`].
pub fn scale_to_layout(
    window: &Rect,
    saved_monitor_id: Option<&str>,
    saved: &[MonitorInfo],
    current: &[MonitorInfo],
) -> Rect {
    let (Some(from), Some(to)) = (
        select_monitor(window, saved_monitor_id, saved),
        select_monitor(window, saved_monitor_id, current),
    ) else {
        return *window;
    };
    let (src, dst) = (&from.work_area, &to.work_area);
    if src.width <= 0 || src.height <= 0 || dst.width <= 0 || dst.height <= 0 {
        return *window;
    }
    if src == dst {
        return *window;
    }
    let fx = f64::from(dst.width) / f64::from(src.width);
    let fy = f64::from(dst.height) / f64::from(src.height);
    let scale_pos = |v: i32, src_origin: i32, dst_origin: i32, f: f64| -> i32 {
        let delta = ((f64::from(v) - f64::from(src_origin)) * f).round();
        let pos = (f64::from(dst_origin) + delta).clamp(f64::from(i32::MIN), f64::from(i32::MAX));
        pos as i32
    };
    let scale_dim = |d: i32, f: f64| -> i32 {
        let scaled = (f64::from(d) * f).round().clamp(1.0, f64::from(i32::MAX));
        scaled as i32
    };
    Rect {
        x: scale_pos(window.x, src.x, dst.x, fx),
        y: scale_pos(window.y, src.y, dst.y, fy),
        width: scale_dim(window.width, fx),
        height: scale_dim(window.height, fy),
    }
}

/// Width in pixels at 100% scale of the invisible border Windows draws around a
/// window for resizing. It is part of the window's rectangle, on the left, the
/// right and the bottom.
const INVISIBLE_FRAME: f64 = 8.0;

/// Final placement for a saved window on the current display configuration,
/// guaranteeing the window is fully reachable.
///
/// A window snapped to a side of the screen reaches past the work area by its
/// invisible border. That is where Windows itself puts it, so it is left there:
/// moving it inside would open a gap at the edge of the screen and make two
/// windows snapped side by side overlap.
pub fn placement_for(
    window: &Rect,
    saved_monitor_id: Option<&str>,
    monitors: &[MonitorInfo],
) -> Option<Rect> {
    let monitor = select_monitor(window, saved_monitor_id, monitors)?;
    let area = &monitor.work_area;
    let scale = f64::from(monitor.dpi.unwrap_or(96)) / 96.0;
    let frame = (INVISIBLE_FRAME * scale).round() as i32;
    let mut placed = window.fit_within(area);
    if window.x >= area.x.saturating_sub(frame)
        && window.right() <= area.right().saturating_add(frame)
    {
        (placed.x, placed.width) = (window.x, window.width);
    }
    if window.y >= area.y && window.bottom() <= area.bottom().saturating_add(frame) {
        (placed.y, placed.height) = (window.y, window.height);
    }
    Some(placed)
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

    fn monitor(id: &str, primary: bool, rect: Rect) -> MonitorInfo {
        let work_area = Rect {
            height: rect.height - 40,
            ..rect
        };
        MonitorInfo {
            id: id.into(),
            primary,
            rect,
            work_area,
            dpi: Some(96),
        }
    }

    #[test]
    fn fit_within_shifts_and_shrinks() {
        let area = r(0, 0, 1920, 1040);
        assert_eq!(
            r(1800, 900, 400, 300).fit_within(&area),
            r(1520, 740, 400, 300)
        );
        assert_eq!(
            r(-50, -50, 3000, 2000).fit_within(&area),
            r(0, 0, 1920, 1040)
        );
        assert_eq!(
            r(100, 100, 800, 600).fit_within(&area),
            r(100, 100, 800, 600)
        );
    }

    #[test]
    fn side_by_side_windows_stay_side_by_side_on_a_smaller_display() {
        let big = vec![monitor("A", true, r(0, 0, 3840, 2200))];
        let small = vec![monitor("L", true, r(0, 0, 1920, 1120))];
        let left = r(0, 0, 1920, 2160);
        let right = r(1920, 0, 1920, 2160);
        let l = scale_to_layout(&left, Some("A"), &big, &small).fit_within(&small[0].work_area);
        let rr = scale_to_layout(&right, Some("A"), &big, &small).fit_within(&small[0].work_area);
        assert_eq!((l.x, l.width), (0, 960));
        assert_eq!((rr.x, rr.width), (960, 960));
    }

    #[test]
    fn the_same_size_display_changes_nothing() {
        let a = vec![monitor("A", true, r(0, 0, 1920, 1080))];
        let b = vec![monitor("B", true, r(0, 0, 1920, 1080))];
        let w = r(123, 45, 801, 599);
        assert_eq!(scale_to_layout(&w, Some("A"), &a, &b), w);
        assert_eq!(scale_to_layout(&w, Some("A"), &[], &b), w);
        assert_eq!(scale_to_layout(&w, Some("A"), &a, &[]), w);
    }

    #[test]
    fn a_second_monitor_is_scaled_into_the_one_it_falls_back_to() {
        let saved = vec![
            monitor("A", true, r(0, 0, 1920, 1080)),
            monitor("B", false, r(1920, 0, 2560, 1440)),
        ];
        let now = vec![monitor("A", true, r(0, 0, 1920, 1080))];
        // The right half of B moves to the right half of A.
        let w = r(1920 + 1280, 0, 1280, 1400);
        let placed = scale_to_layout(&w, Some("B"), &saved, &now);
        assert_eq!((placed.x, placed.width), (960, 960));
    }

    #[test]
    fn missing_monitor_falls_back_to_primary() {
        // Window was on a right-hand monitor that has been disconnected.
        let monitors = vec![monitor("DISPLAY1", true, r(0, 0, 1920, 1080))];
        let saved = r(2100, 100, 1200, 800);
        let placed = placement_for(&saved, Some("DISPLAY2"), &monitors).unwrap();
        assert_eq!(placed, r(720, 100, 1200, 800));
    }

    #[test]
    fn snapped_windows_keep_their_exact_place() {
        // As Windows reports them at 1920x1080: 7 px of invisible border past
        // the left, right and bottom edges of the work area.
        let monitors = vec![monitor("A", true, r(0, 0, 1920, 1080))];
        for snapped in [
            r(-7, 0, 974, 1047),
            r(953, 0, 974, 1047),
            r(-7, 0, 1934, 527),
            r(953, 520, 974, 527),
        ] {
            assert_eq!(placement_for(&snapped, Some("A"), &monitors), Some(snapped));
        }
        // On a second display, which doesn't start at zero.
        let two = vec![monitor("B", false, r(1920, 0, 1920, 1080))];
        let snapped = r(1913, 0, 974, 1047);
        assert_eq!(placement_for(&snapped, Some("B"), &two), Some(snapped));
    }

    #[test]
    fn the_allowed_border_follows_the_display_scale() {
        let mut m = monitor("A", true, r(0, 0, 3840, 2160));
        let snapped = r(-13, 0, 1946, 2133);
        assert_eq!(
            placement_for(&snapped, Some("A"), std::slice::from_ref(&m)),
            Some(r(0, 0, 1946, 2120)),
            "13 px is more than the border at 100%"
        );
        m.dpi = Some(192);
        assert_eq!(placement_for(&snapped, Some("A"), &[m]), Some(snapped));
    }

    #[test]
    fn windows_past_the_edge_by_more_than_the_border_are_brought_back() {
        let monitors = vec![monitor("A", true, r(0, 0, 1920, 1080))];
        let place = |w: Rect| placement_for(&w, Some("A"), &monitors).unwrap();
        assert_eq!(place(r(-40, 100, 800, 600)), r(0, 100, 800, 600));
        assert_eq!(place(r(1500, 100, 800, 600)), r(1120, 100, 800, 600));
        assert_eq!(place(r(100, 700, 800, 600)), r(100, 440, 800, 600));
        // The title bar never goes above the screen, not even by the border.
        assert_eq!(place(r(100, -7, 800, 600)), r(100, 0, 800, 600));
        // One axis is off the screen: the other keeps its snapped place.
        assert_eq!(place(r(-7, 900, 974, 600)), r(-7, 440, 974, 600));
    }

    #[test]
    fn prefers_saved_monitor_then_overlap() {
        let monitors = vec![
            monitor("A", true, r(0, 0, 1920, 1080)),
            monitor("B", false, r(1920, 0, 2560, 1440)),
        ];
        let w = r(1800, 0, 600, 400); // mostly on B
        assert_eq!(select_monitor(&w, Some("A"), &monitors).unwrap().id, "A");
        assert_eq!(select_monitor(&w, None, &monitors).unwrap().id, "B");
        assert_eq!(select_monitor(&w, Some("gone"), &monitors).unwrap().id, "B");
        assert!(select_monitor(&w, None, &[]).is_none());
    }

    #[test]
    fn same_size_disconnected_second_monitor_translates_to_primary() {
        let saved = vec![
            monitor("A", true, r(0, 0, 1920, 1080)),
            monitor("B", false, r(1920, 0, 1920, 1080)),
        ];
        let now = vec![monitor("A", true, r(0, 0, 1920, 1080))];
        // Window sat at x=200 on monitor B (global x=2120); disconnecting B
        // should land it at x=200 on monitor A, not slammed against the right edge.
        let w = r(1920 + 200, 100, 800, 600);
        let placed = scale_to_layout(&w, Some("B"), &saved, &now);
        assert_eq!(placed, r(200, 100, 800, 600));
    }

    #[test]
    fn extreme_coordinates_do_not_overflow() {
        let big = r(i32::MAX - 10, i32::MAX - 10, 500, 500);
        assert_eq!(big.right(), i32::MAX);
        assert_eq!(big.bottom(), i32::MAX);
        let area = r(0, 0, 1920, 1080);
        let fit = big.fit_within(&area);
        assert_eq!(fit, r(1420, 580, 500, 500));
        assert_eq!(big.intersection_area(&area), 0);
        let neg = r(i32::MIN, i32::MIN, -10, -10);
        assert_eq!(neg.fit_within(&area), r(0, 0, 0, 0));
    }
}
