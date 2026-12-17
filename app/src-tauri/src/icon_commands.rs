//! Tauri commands for desktop shortcuts and custom workspace icons.

use std::path::{Path, PathBuf};

use tauri::State;

use crate::commands::{blocking, open};
use crate::dto::*;
use crate::error::{CmdResult, CommandError, ErrorCode};
use crate::state::AppState;

/// Put an icon on the desktop that restores `workspace` with a double-click
/// (same as `contextflow shortcut`). With `overwrite` off, an existing icon of
/// the same name is reported as `already_exists` so the UI can ask first.
#[tauri::command]
pub async fn create_shortcut(
    state: State<'_, AppState>,
    workspace: String,
    overwrite: Option<bool>,
) -> CmdResult<ShortcutCreated> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        // A non-default database or config is remembered in the icon, so it
        // opens the same data the app is showing.
        let db_arg = std::env::var_os("CONTEXTFLOW_DB").map(|_| path.clone());
        let config_arg = std::env::var_os("CONTEXTFLOW_CONFIG")
            .map(PathBuf::from)
            .filter(|p| p.exists());
        let created = cf_app::workspace::create_workspace_shortcut(
            &db,
            &cf_app::workspace::CreateShortcutRequest {
                workspace: &workspace,
                display_name: None,
                folder: None,
                db_path: &path,
                db_arg: db_arg.as_deref(),
                config_arg: config_arg.as_deref(),
                overwrite: overwrite.unwrap_or(false),
            },
        )?;
        tracing::info!(workspace = %created.workspace.name, "desktop shortcut created from the app");
        Ok(ShortcutCreated {
            path: created.path.display().to_string(),
        })
    })
    .await
}

/// Desktop icons that restore this workspace, for the delete dialog.
#[tauri::command]
pub async fn get_workspace_shortcuts(
    state: State<'_, AppState>,
    workspace: String,
) -> CmdResult<Vec<String>> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        Ok(
            cf_app::shortcut::find_for_workspace(&ctx.id.to_string(), None)?
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
        )
    })
    .await
}

fn icon_info(icon: Option<&Path>) -> CmdResult<WorkspaceIcon> {
    use base64::Engine as _;
    let Some(icon) = icon else {
        return Ok(WorkspaceIcon {
            custom: false,
            data_url: None,
        });
    };
    let bytes = std::fs::read(icon)
        .map_err(|e| CommandError::new(ErrorCode::Internal, format!("reading the icon: {e}")))?;
    Ok(WorkspaceIcon {
        custom: true,
        data_url: Some(format!(
            "data:image/x-icon;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )),
    })
}

/// Set (`picture = Some`) or reset (`None`) a workspace's icon, and change it
/// on its desktop shortcut if there is one.
fn apply_icon(db_path: &Path, workspace: &str, picture: Option<&[u8]>) -> CmdResult<IconUpdate> {
    let db = open(db_path)?;
    let ctx = db.find_context(workspace)?;
    let id = ctx.id.to_string();
    let dir = cf_app::icons::icon_dir(db_path);
    let icon = match picture {
        Some(bytes) => Some(
            cf_app::icons::set_custom_icon(&dir, &id, bytes)
                .map_err(|e| CommandError::new(ErrorCode::Conflict, format!("{e:#}")))?,
        ),
        None => {
            cf_app::icons::clear_custom_icon(&dir, &id);
            None
        }
    };
    let shortcuts = cf_app::shortcut::update_icon(&id, None, icon.as_deref())?;
    Ok(IconUpdate {
        icon: icon_info(icon.as_deref())?,
        shortcut_path: shortcuts.first().map(|p| p.display().to_string()),
    })
}

#[tauri::command]
pub async fn get_workspace_icon(
    state: State<'_, AppState>,
    workspace: String,
) -> CmdResult<WorkspaceIcon> {
    let path = state.paths.db.clone();
    blocking(move || {
        let db = open(&path)?;
        let ctx = db.find_context(&workspace)?;
        let icon = cf_app::icons::custom_icon(&cf_app::icons::icon_dir(&path), &ctx.id.to_string());
        icon_info(icon.as_deref())
    })
    .await
}

/// The picture arrives as the raw request body (no JSON number arrays for a
/// multi-megabyte photo); the workspace name, URI-encoded, in `x-workspace`.
#[tauri::command]
pub async fn set_workspace_icon(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> CmdResult<IconUpdate> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(CommandError::new(
            ErrorCode::Internal,
            "expected the picture as raw bytes",
        ));
    };
    let workspace = request
        .headers()
        .get("x-workspace")
        .and_then(|v| v.to_str().ok())
        .map(percent_decode)
        .ok_or_else(|| CommandError::new(ErrorCode::Internal, "missing x-workspace header"))?;
    let bytes = bytes.clone();
    let path = state.paths.db.clone();
    blocking(move || apply_icon(&path, &workspace, Some(&bytes))).await
}

#[tauri::command]
pub async fn reset_workspace_icon(
    state: State<'_, AppState>,
    workspace: String,
) -> CmdResult<IconUpdate> {
    let path = state.paths.db.clone();
    blocking(move || apply_icon(&path, &workspace, None)).await
}

/// Undo `encodeURIComponent` (headers must be ASCII; names may not be).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn percent_decoding_undoes_encode_uri_component() {
        use super::percent_decode;
        assert_eq!(percent_decode("Chess"), "Chess");
        assert_eq!(
            percent_decode("Uni%20Dev%3A%20%C3%A9t%C3%A9"),
            "Uni Dev: été"
        );
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%2"), "%2");
    }
}
