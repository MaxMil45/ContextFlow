//! Display-aware layouts: one workspace, a layout per display setup.
//!
//! Every snapshot records the monitors that were connected. So a workspace
//! captured docked and again on the laptop screen already holds a layout for
//! each. When nothing chooses a version (no `--version`, nothing pinned),
//! restore prefers the newest snapshot saved with the same monitors as now,
//! however many were saved since, and falls back to the newest snapshot when
//! none matches.

pub use cf_core::geometry::same_setup;
use cf_core::{ContextId, MonitorInfo};
use cf_storage::Database;

/// The version of a workspace to restore with the `current` screens: the newest
/// one saved with them, or `None` when that is the newest of all or nothing
/// matches (then the newest is used as before).
pub fn pick(
    db: &Database,
    workspace: ContextId,
    current: &[MonitorInfo],
) -> cf_storage::Result<Option<u32>> {
    let newest = db.list_snapshots(workspace)?.first().map(|s| s.version);
    let matching = db.newest_with_setup(workspace, current)?;
    Ok(matching.filter(|v| Some(*v) != newest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cf_core::{CaptureStatus, Rect, SnapshotPayload};

    fn screen(id: &str, x: i32, w: i32, primary: bool) -> MonitorInfo {
        let rect = Rect {
            x,
            y: 0,
            width: w,
            height: 1080,
        };
        MonitorInfo {
            id: id.into(),
            primary,
            rect,
            work_area: rect,
            dpi: None,
        }
    }

    #[test]
    fn the_newest_layout_for_these_screens_is_chosen() {
        let laptop = vec![screen("LAPTOP", 0, 1920, true)];
        let docked = vec![
            screen("LAPTOP", 0, 1920, false),
            screen("DELL", 1920, 2560, true),
        ];
        let other = vec![screen("TV", 0, 3840, true)];
        let mut db = Database::open_in_memory().unwrap();
        let ws = db.create_context("Work", None).unwrap().id;
        assert_eq!(pick(&db, ws, &docked).unwrap(), None, "nothing saved");
        // v1 and v2 docked, then many on the laptop.
        for monitors in [&docked, &docked].into_iter().chain([&laptop; 40]) {
            let payload = SnapshotPayload {
                monitors: monitors.clone(),
                ..Default::default()
            };
            db.create_snapshot(ws, payload, CaptureStatus::Complete)
                .unwrap();
        }
        let pick = |screens: &[MonitorInfo]| pick(&db, ws, screens).unwrap();
        assert_eq!(pick(&docked), Some(2), "the newest docked layout");
        assert_eq!(pick(&laptop), None, "the newest already fits");
        assert_eq!(pick(&other), None, "nothing fits: keep the newest");
        assert_eq!(pick(&[]), None);
        let matching = |screens: &[MonitorInfo]| db.newest_with_setup(ws, screens).unwrap();
        assert_eq!(matching(&docked), Some(2));
        assert_eq!(matching(&laptop), Some(42));
        assert_eq!(matching(&other), None);
        assert_eq!(matching(&[]), None);
    }

    #[test]
    fn order_of_monitors_does_not_matter_but_arrangement_does() {
        let a = vec![screen("A", 0, 1920, true), screen("B", 1920, 1920, false)];
        let b = vec![screen("B", 1920, 1920, false), screen("A", 0, 1920, true)];
        assert!(same_setup(&a, &b));
        let swapped = vec![screen("A", 1920, 1920, true), screen("B", 0, 1920, false)];
        assert!(!same_setup(&a, &swapped));
    }
}
