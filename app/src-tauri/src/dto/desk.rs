//! The desk preview: what a small drawing of a saved workspace needs.

use serde::Serialize;
use ts_rs::TS;

/// Where a workspace's windows were when it was saved. It never carries window
/// titles: the drawing only names programs, so a hidden title can't show.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct DeskPreview {
    /// The version a restore would use now.
    pub version: u32,
    /// Chosen over a newer version because it was saved with the displays
    /// connected now.
    pub fits_displays: bool,
    /// Empty for a version saved without display details.
    pub monitors: Vec<DeskMonitor>,
    /// Top of the stack first, as saved.
    pub windows: Vec<DeskWindow>,
}

/// In physical pixels of the whole desktop, so it can start below zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[ts(export, export_to = "../../src/bindings/")]
pub struct DeskRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct DeskMonitor {
    pub rect: DeskRect,
    /// Without the taskbar: what a maximized window fills.
    pub work_area: DeskRect,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub struct DeskWindow {
    pub application_id: String,
    pub state: DeskWindowState,
    /// Of a maximized or minimized window, the place it goes back to when it
    /// is made normal again: not where it is.
    pub rect: DeskRect,
    /// Its display's place in `monitors`.
    pub monitor: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../src/bindings/")]
pub enum DeskWindowState {
    Normal,
    Maximized,
    Minimized,
}
