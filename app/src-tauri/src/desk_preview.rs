//! What a saved workspace looked like, for the small drawing on its page and in
//! the switcher. Made only from what is already saved. The pictures of its windows
//! are asked for apart, so the drawing never waits for them.

use base64::Engine as _;
use tauri::State;

use cf_app::session::RestoreArgs;
use cf_core::geometry::select_monitor;
use cf_core::{DisplayState, MonitorInfo, Rect, SnapshotPayload};

use crate::commands::{blocking, open};
use crate::dto::{
    DeskMonitor, DeskPicture, DeskPictures, DeskPreview, DeskRect, DeskWindow, DeskWindowState,
};
use crate::error::CmdResult;
use crate::state::AppState;

/// Of the version a restore would use: `version` when one is picked, else the
/// one the restore chooses itself.
#[tauri::command]
pub async fn get_desk_preview(
    state: State<'_, AppState>,
    workspace: String,
    version: Option<u32>,
) -> CmdResult<DeskPreview> {
    let path = state.paths.db.clone();
    let match_display = RestoreArgs::new(&state.config(), None).match_display;
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        let (snapshot, fits_displays) =
            cf_app::display::snapshot_to_restore(&db, &ctx, version, match_display, || {
                cf_windows::enumerate_monitors().unwrap_or_default()
            })?;
        Ok(preview(snapshot.version, fits_displays, &snapshot.payload))
    })
    .await
}

/// The pictures of the windows in one version, for the drawing made with
/// [`get_desk_preview`]. The only way a window of the app can read them.
#[tauri::command]
pub async fn get_desk_pictures(
    state: State<'_, AppState>,
    workspace: String,
    version: u32,
) -> CmdResult<DeskPictures> {
    let path = state.paths.db.clone();
    let on = state.config().capture.window_pictures;
    blocking(move || {
        if !on {
            return Ok(DeskPictures::default());
        }
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        let snapshot = db.get_snapshot(ctx.id, Some(version))?;
        let taken = cf_app::pictures::read(&path, snapshot.id);
        Ok(pictures(taken))
    })
    .await
}

fn pictures(taken: Option<Vec<(u32, Vec<u8>)>>) -> DeskPictures {
    DeskPictures {
        on: true,
        taken: taken.is_some(),
        windows: (taken.unwrap_or_default().into_iter())
            .map(|(window, jpeg)| DeskPicture {
                window,
                url: format!(
                    "data:image/jpeg;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(jpeg)
                ),
            })
            .collect(),
    }
}

fn preview(version: u32, fits_displays: bool, saved: &SnapshotPayload) -> DeskPreview {
    let monitors: Vec<MonitorInfo> = saved
        .monitors
        .iter()
        .filter(|m| m.rect.width > 0 && m.rect.height > 0)
        .cloned()
        .collect();
    let windows = saved
        .windows
        .iter()
        .map(|w| {
            let on = select_monitor(&w.rect, w.monitor_id.as_deref(), &monitors);
            DeskWindow {
                application_id: w.application_id.clone(),
                state: match w.display_state {
                    DisplayState::Normal => DeskWindowState::Normal,
                    DisplayState::Maximized => DeskWindowState::Maximized,
                    DisplayState::Minimized => DeskWindowState::Minimized,
                },
                rect: rect(&w.rect),
                monitor: on
                    .and_then(|on| monitors.iter().position(|m| std::ptr::eq(m, on)))
                    .map(|i| i as u32),
            }
        })
        .collect();
    DeskPreview {
        version,
        fits_displays,
        monitors: monitors
            .iter()
            .map(|m| DeskMonitor {
                rect: rect(&m.rect),
                work_area: rect(&m.work_area),
            })
            .collect(),
        windows,
    }
}

fn rect(r: &Rect) -> DeskRect {
    DeskRect {
        x: r.x,
        y: r.y,
        width: r.width,
        height: r.height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cf_core::{WindowState, HIDDEN_TITLE};

    fn area(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn monitor(id: &str, primary: bool, rect: Rect) -> MonitorInfo {
        MonitorInfo {
            id: id.into(),
            primary,
            rect,
            work_area: Rect {
                height: (rect.height - 48).max(0),
                ..rect
            },
            dpi: None,
        }
    }

    fn window(app: &str, title: &str, on: Option<&str>, state: DisplayState) -> WindowState {
        WindowState {
            application_id: app.into(),
            title: title.into(),
            window_class: None,
            monitor_id: on.map(Into::into),
            rect: area(-900, 100, 400, 300),
            display_state: state,
            process_group: None,
        }
    }

    #[test]
    fn keeps_the_stacking_order_and_finds_each_display() {
        let saved = SnapshotPayload {
            monitors: vec![
                monitor("BROKEN", false, area(0, 0, 0, 0)),
                monitor("MAIN", true, area(0, 0, 1920, 1080)),
                monitor("LEFT", false, area(-1080, -400, 1080, 1920)),
            ],
            windows: vec![
                window("top", "", Some("MAIN"), DisplayState::Maximized),
                window("middle", "", Some("GONE"), DisplayState::Normal),
                window("bottom", "", None, DisplayState::Minimized),
            ],
            ..Default::default()
        };
        let p = preview(7, true, &saved);
        assert_eq!((p.version, p.fits_displays), (7, true));
        assert_eq!(p.monitors.len(), 2, "a display without a size is left out");
        assert_eq!(p.monitors[1].rect.x, -1080);
        assert_eq!(p.monitors[0].work_area.height, 1032);
        let seen: Vec<_> = p
            .windows
            .iter()
            .map(|w| (w.application_id.as_str(), w.monitor, w.state))
            .collect();
        assert_eq!(
            seen,
            [
                ("top", Some(0), DeskWindowState::Maximized),
                ("middle", Some(1), DeskWindowState::Normal),
                ("bottom", Some(1), DeskWindowState::Minimized),
            ]
        );
    }

    #[test]
    fn a_version_without_displays_still_lists_its_programs() {
        let saved = SnapshotPayload {
            windows: vec![window("notepad", "", None, DisplayState::Normal)],
            ..Default::default()
        };
        let p = preview(1, false, &saved);
        assert!(p.monitors.is_empty());
        assert_eq!(p.windows[0].monitor, None);
        assert!(preview(1, false, &SnapshotPayload::default())
            .windows
            .is_empty());
    }

    #[test]
    fn pictures_none_were_taken_of_differ_from_a_version_without_any() {
        let none = pictures(None);
        assert!(none.on && !none.taken && none.windows.is_empty());
        let empty = pictures(Some(Vec::new()));
        assert!(empty.taken && empty.windows.is_empty());
        let one = pictures(Some(vec![(3, vec![0xFF, 0xD8, 0xFF])]));
        assert_eq!(one.windows[0].window, 3);
        assert_eq!(one.windows[0].url, "data:image/jpeg;base64,/9j/");
        assert!(!DeskPictures::default().on);
    }

    #[test]
    fn no_window_title_is_ever_sent() {
        let saved = SnapshotPayload {
            windows: vec![
                window("a", "Secret plans", None, DisplayState::Normal),
                window("b", HIDDEN_TITLE, None, DisplayState::Normal),
            ],
            ..Default::default()
        };
        let sent = serde_json::to_string(&preview(1, false, &saved)).unwrap();
        assert!(!sent.contains("Secret plans") && !sent.contains(HIDDEN_TITLE));
        assert!(!sent.contains("title"));
    }
}
