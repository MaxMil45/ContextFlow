//! Display-aware layouts: one workspace, a layout per display setup.
//!
//! Every snapshot records the monitors that were connected. So a workspace
//! captured docked and again on the laptop screen already holds a layout for
//! each. When nothing chooses a version (no `--version`, nothing pinned),
//! restore prefers the newest snapshot saved with the same monitors as now,
//! however many were saved since, and falls back to the newest snapshot when
//! none matches.

pub use cf_core::geometry::same_setup;
use cf_core::{Context, ContextId, MonitorInfo, Snapshot};
use cf_storage::Database;

/// The version of a workspace to restore with the `current` screens: the newest
/// one saved with them, or `None` when that is the newest of all or nothing
/// matches (then the newest is used as before).
pub fn pick(
    db: &Database,
    workspace: ContextId,
    current: &[MonitorInfo],
) -> cf_storage::Result<Option<u32>> {
    let newest = db.newest_version(workspace)?;
    let matching = db.newest_with_setup(workspace, current)?;
    Ok(matching.filter(|v| Some(*v) != newest))
}

/// The snapshot a restore of `workspace` uses, checked for damage: the version
/// asked for, else the pinned one, else (with `match_display`) the newest saved
/// with the screens connected now, else the newest. Also says whether it was
/// chosen over a newer one because it fits these screens.
///
/// The restore and the desk preview both call this, so the preview can't show
/// another version. `current` is only asked for the screens when they matter.
pub fn snapshot_to_restore(
    db: &Database,
    workspace: &Context,
    version: Option<u32>,
    match_display: bool,
    current: impl FnOnce() -> Vec<MonitorInfo>,
) -> anyhow::Result<(Snapshot, bool)> {
    let id = workspace.id;
    let mut fits_displays = false;
    let version = match version {
        Some(v) => Some(v),
        None => match db.pinned_version(id)? {
            Some(pinned) => Some(pinned),
            None if match_display => {
                let chosen = pick(db, id, &current())?;
                fits_displays = chosen.is_some();
                chosen
            }
            None => None,
        },
    };
    let snapshot = db.get_snapshot(id, version)?;

    // Refuse to act on a snapshot that fails its integrity check.
    let check = db.verify_snapshot(id, Some(snapshot.version))?;
    if !check.ok() {
        anyhow::bail!(
            "snapshot v{} of '{}' failed its integrity check and was not restored",
            snapshot.version,
            workspace.name
        );
    }
    Ok((snapshot, fits_displays))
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
    fn the_version_asked_for_then_the_pinned_one_then_the_layout_for_these_screens() {
        let laptop = vec![screen("LAPTOP", 0, 1920, true)];
        let docked = vec![
            screen("LAPTOP", 0, 1920, false),
            screen("DELL", 1920, 2560, true),
        ];
        let mut db = Database::open_in_memory().unwrap();
        let ws = db.create_context("Work", None).unwrap();
        for monitors in [&laptop, &docked, &laptop] {
            let payload = SnapshotPayload {
                monitors: monitors.clone(),
                ..Default::default()
            };
            db.create_snapshot(ws.id, payload, CaptureStatus::Complete)
                .unwrap();
        }
        let chosen = |db: &Database, asked, matching, screens: &[MonitorInfo]| {
            let (s, fits) =
                snapshot_to_restore(db, &ws, asked, matching, || screens.to_vec()).unwrap();
            (s.version, fits)
        };
        assert_eq!(chosen(&db, None, true, &docked), (2, true));
        assert_eq!(chosen(&db, None, true, &laptop), (3, false));
        assert_eq!(chosen(&db, None, false, &docked), (3, false), "turned off");
        assert_eq!(chosen(&db, Some(1), true, &docked), (1, false));
        db.set_pinned_version(ws.id, Some(1)).unwrap();
        assert_eq!(chosen(&db, None, true, &docked), (1, false), "pinned wins");
        assert_eq!(chosen(&db, Some(3), true, &docked), (3, false));

        let empty = db.create_context("Empty", None).unwrap();
        assert!(snapshot_to_restore(&db, &empty, None, true, Vec::new).is_err());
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
