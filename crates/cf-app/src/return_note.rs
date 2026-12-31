//! The note you leave for when you come back ("reply to the pricing objection").
//!
//! It is saved with the workspace's snapshot, but leaving doesn't always make
//! one: the workspace may be set to always restore as captured, saving may be
//! off, or none of its programs may be open. So the note is also kept here, on
//! its own, until a newer version of the workspace takes its place.

use cf_core::{ContextId, Snapshot};
use cf_storage::Database;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Kept {
    note: String,
    /// The workspace's newest version when it was written.
    version: Option<u32>,
}

/// What was typed, without the space around it. `None` when that is nothing.
pub fn tidy(note: Option<&str>) -> Option<String> {
    note.map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| n.chars().take(500).collect())
}

/// Keep `note` for coming back to `id`. Not being able to costs only the note.
pub(crate) fn keep(db: &Database, id: ContextId, note: String) {
    let kept = db.newest_version(id).map_err(anyhow::Error::from);
    let kept = kept.and_then(|version| {
        let json = serde_json::to_string(&Kept { note, version })?;
        Ok(db.set_state_value(&cf_storage::return_note_key(id), Some(&json))?)
    });
    if let Err(e) = kept {
        tracing::warn!("could not keep the note for coming back: {e:#}");
    }
}

/// The note kept for `id`, unless the workspace has been saved again since.
pub(crate) fn kept(db: &Database, id: ContextId) -> Option<String> {
    let json = db.state_value(&cf_storage::return_note_key(id)).ok()??;
    let kept: Kept = serde_json::from_str(&json).ok()?;
    (db.newest_version(id).ok()? == kept.version).then_some(kept.note)
}

/// The note to show with `snapshot`: the last one left, or the snapshot's own
/// if an older version was `chosen`.
pub fn to_show(db: &Database, snapshot: &Snapshot, chosen: Option<u32>) -> Option<String> {
    let id = snapshot.context_id;
    let current = chosen.is_none()
        || chosen == db.newest_version(id).ok().flatten()
        || chosen == db.pinned_version(id).ok().flatten();
    current
        .then(|| kept(db, id))
        .flatten()
        .or_else(|| snapshot.payload.own_note().map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cf_core::{CaptureStatus, SnapshotPayload};

    fn save(db: &mut Database, id: ContextId, note: &str) -> Snapshot {
        let payload = SnapshotPayload {
            notes: vec![note.into()],
            ..Default::default()
        };
        db.create_snapshot(id, payload, CaptureStatus::Complete)
            .unwrap()
    }

    #[test]
    fn the_last_note_left_is_shown_until_the_workspace_is_saved_again() {
        let mut db = Database::open_in_memory().unwrap();
        let id = db.create_context("Sales", None).unwrap().id;
        let first = save(&mut db, id, "first");
        let second = save(&mut db, id, "second");
        assert_eq!(to_show(&db, &second, None).as_deref(), Some("second"));

        keep(&db, id, "reply to the objection".into());
        let left = Some("reply to the objection");
        assert_eq!(to_show(&db, &second, None).as_deref(), left);
        assert_eq!(to_show(&db, &second, Some(2)).as_deref(), left);
        // An older version chosen on purpose has its own, a pinned one doesn't.
        assert_eq!(to_show(&db, &first, Some(1)).as_deref(), Some("first"));
        db.set_pinned_version(id, Some(1)).unwrap();
        assert_eq!(to_show(&db, &first, Some(1)).as_deref(), left);
        assert_eq!(to_show(&db, &first, None).as_deref(), left);

        let third = save(&mut db, id, "third");
        assert_eq!(to_show(&db, &third, None).as_deref(), Some("third"));
    }

    #[test]
    fn deleting_the_workspace_deletes_the_note() {
        let db = Database::open_in_memory().unwrap();
        let id = db.create_context("Sales", None).unwrap().id;
        keep(&db, id, "private".into());
        db.delete_context(id).unwrap();
        let key = cf_storage::return_note_key(id);
        assert_eq!(db.state_value(&key).unwrap(), None);
    }
}
