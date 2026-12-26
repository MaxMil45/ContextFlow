use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Version of the [`SnapshotPayload`] layout. Bump when the payload shape changes
/// in a way that older readers cannot understand, and add a migration path.
pub const PAYLOAD_SCHEMA_VERSION: u32 = 1;

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s).map(Self)
            }
        }
    };
}

id_type!(
    /// Stable identity of a workspace ("context").
    ContextId
);
id_type!(
    /// Stable identity of one immutable snapshot.
    SnapshotId
);

/// A named, user-owned workspace. Its history lives in [`Snapshot`]s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub id: ContextId,
    pub name: String,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub is_archived: bool,
}

/// Outcome of the capture that produced a snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureStatus {
    /// Every requested component was captured.
    Complete,
    /// Some components failed; the snapshot is still usable.
    Partial,
    /// Nothing useful was captured (kept for diagnostics).
    Failed,
}

impl CaptureStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Partial => "partial",
            Self::Failed => "failed",
        }
    }
}

impl FromStr for CaptureStatus {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "complete" => Ok(Self::Complete),
            "partial" => Ok(Self::Partial),
            "failed" => Ok(Self::Failed),
            other => Err(format!("unknown capture status '{other}'")),
        }
    }
}

/// An immutable, versioned record of a workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: SnapshotId,
    pub context_id: ContextId,
    pub version: u32,
    pub created_at: DateTime<Utc>,
    /// SHA-256 (hex) of the canonical JSON encoding of `payload`.
    pub hash: String,
    pub capture_status: CaptureStatus,
    pub payload: SnapshotPayload,
}

/// Snapshot header without the payload, for listings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotSummary {
    pub id: SnapshotId,
    pub version: u32,
    pub created_at: DateTime<Utc>,
    pub hash: String,
    pub capture_status: CaptureStatus,
}

/// Everything captured about a workspace at one point in time.
///
/// The payload is the unit that is hashed and stored. It must never contain
/// credentials, cookies or tokens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotPayload {
    pub schema_version: u32,
    #[serde(default)]
    pub applications: Vec<ApplicationState>,
    #[serde(default)]
    pub windows: Vec<WindowState>,
    #[serde(default)]
    pub monitors: Vec<MonitorInfo>,
    #[serde(default)]
    pub git: Vec<GitState>,
    #[serde(default)]
    pub notes: Vec<String>,
    /// Free-form capture metadata (ContextFlow version, capture duration, ...).
    #[serde(default)]
    pub metadata: BTreeMap<String, serde_json::Value>,
}

impl Default for SnapshotPayload {
    fn default() -> Self {
        Self {
            schema_version: PAYLOAD_SCHEMA_VERSION,
            applications: Vec::new(),
            windows: Vec::new(),
            monitors: Vec::new(),
            git: Vec::new(),
            notes: Vec::new(),
            metadata: BTreeMap::new(),
        }
    }
}

/// Set in [`SnapshotPayload::metadata`] on a version made by taking things out.
const EDITED_BY_HAND: &str = "edited_by_hand";
/// How many of the last [`SnapshotPayload::notes`] say what was taken out
/// ("Removed Chess") rather than being the user's own words.
const EDIT_NOTES: &str = "edit_notes";
/// Set in [`SnapshotPayload::metadata`] on an automatic save that is kept in the
/// history but not used as the newest version. Storage reads it by this name.
pub const SET_ASIDE: &str = "set_aside";

impl SnapshotPayload {
    /// The last note the user wrote. What ContextFlow noted itself when things
    /// were taken out of the workspace comes after it and is passed over.
    pub fn own_note(&self) -> Option<&str> {
        self.notes
            .iter()
            .rev()
            .nth(self.edit_note_count())
            .map(String::as_str)
    }

    /// Mark this version as kept in the history only (see [`SET_ASIDE`]).
    pub fn set_aside(&mut self) {
        self.metadata.insert(SET_ASIDE.into(), true.into());
    }

    pub fn is_set_aside(&self) -> bool {
        self.metadata.get(SET_ASIDE) == Some(&serde_json::Value::Bool(true))
    }

    /// Add notes saying what was taken out, and mark the version as edited. One
    /// that was set aside no longer is: editing it is choosing it.
    pub fn add_edit_notes(&mut self, notes: Vec<String>) {
        let count = self.edit_note_count() + notes.len();
        self.notes.extend(notes);
        self.metadata.remove(SET_ASIDE);
        self.metadata.insert(EDITED_BY_HAND.into(), true.into());
        self.metadata.insert(EDIT_NOTES.into(), count.into());
    }

    fn edit_note_count(&self) -> usize {
        if let Some(n) = self.metadata.get(EDIT_NOTES).and_then(|v| v.as_u64()) {
            return usize::try_from(n).unwrap_or(usize::MAX);
        }
        // Up to 0.2.1 the notes were not counted: go by their wording.
        if self.metadata.get(EDITED_BY_HAND) != Some(&serde_json::Value::Bool(true)) {
            return 0;
        }
        self.notes
            .iter()
            .rev()
            .take_while(|n| n.starts_with("Removed "))
            .count()
    }
}

/// A launchable application that belongs to the workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApplicationState {
    /// Stable, human-readable identity, e.g. `code` or `windowsterminal`.
    pub application_id: String,
    pub executable_path: String,
    #[serde(default)]
    pub launch_arguments: Vec<String>,
    #[serde(default)]
    pub working_directory: Option<String>,
    /// Adapter responsible for application-specific state, if any.
    #[serde(default)]
    pub adapter_id: Option<String>,
    /// Opaque, adapter-versioned state.
    #[serde(default)]
    pub adapter_state: serde_json::Value,
}

/// A rectangle in virtual-screen physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayState {
    Normal,
    Maximized,
    Minimized,
}

impl DisplayState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Maximized => "maximized",
            Self::Minimized => "minimized",
        }
    }
}

/// What is saved as the title of a window whose own title is private.
pub const HIDDEN_TITLE: &str = "(hidden)";

/// Geometry and identity of a top-level window. Window handles are *not*
/// stored: they are temporary OS references.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub application_id: String,
    pub title: String,
    #[serde(default)]
    pub window_class: Option<String>,
    #[serde(default)]
    pub monitor_id: Option<String>,
    pub rect: Rect,
    pub display_state: DisplayState,
    /// Which copy of the program the window belonged to, when it was open more
    /// than once: windows with the same number shared a process. Numbered from
    /// 0 within the application. `None` when one process had all its windows
    /// (the usual case), and in snapshots saved before this was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_group: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorInfo {
    /// Best available stable identifier for the display.
    pub id: String,
    pub primary: bool,
    pub rect: Rect,
    pub work_area: Rect,
    #[serde(default)]
    pub dpi: Option<u32>,
}

/// Read-only Git metadata. ContextFlow never mutates repositories.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GitState {
    pub repository_path: String,
    /// `None` means detached HEAD.
    #[serde(default)]
    pub branch: Option<String>,
    /// `None` means the repository has no commits yet.
    #[serde(default)]
    pub head_commit: Option<String>,
    #[serde(default)]
    pub staged: u32,
    #[serde(default)]
    pub modified: u32,
    #[serde(default)]
    pub untracked: u32,
    #[serde(default)]
    pub conflicted: u32,
    #[serde(default)]
    pub ahead: Option<u32>,
    #[serde(default)]
    pub behind: Option<u32>,
}

/// Outcome of one restoration task (spec §4.4, stage 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreStatus {
    Success,
    PartialSuccess,
    Failed,
    Skipped,
    RequiresUserIntervention,
}

impl RestoreStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::PartialSuccess => "partial_success",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::RequiresUserIntervention => "requires_user_intervention",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noted(notes: &[&str]) -> SnapshotPayload {
        SnapshotPayload {
            notes: notes.iter().map(|n| n.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_own_note_is_the_last_one_the_user_wrote() {
        assert_eq!(noted(&[]).own_note(), None);
        assert_eq!(noted(&["a", "b"]).own_note(), Some("b"));
        // Written by the user, however it starts.
        let mut p = noted(&["Removed the old tests"]);
        assert_eq!(p.own_note(), Some("Removed the old tests"));
        p.set_aside();
        assert!(p.is_set_aside());
        p.add_edit_notes(vec!["Removed chess".into(), "Removed code".into()]);
        assert!(!p.is_set_aside());
        assert_eq!(p.own_note(), Some("Removed the old tests"));
        assert_eq!(p.notes.len(), 3);
    }

    #[test]
    fn versions_edited_before_the_notes_were_counted_are_understood() {
        let mut p = noted(&["ship it", "Removed chess"]);
        p.metadata.insert(EDITED_BY_HAND.into(), true.into());
        assert_eq!(p.own_note(), Some("ship it"));
        p.add_edit_notes(vec!["Removed code".into()]);
        assert_eq!(p.own_note(), Some("ship it"));
    }
}
