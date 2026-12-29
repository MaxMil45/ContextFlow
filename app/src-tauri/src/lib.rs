//! ContextFlow desktop application.
//!
//! The Rust side is a thin shell: every behaviour lives in the `cf-*` crates
//! and is shared with the CLI. This crate wires those into Tauri commands, the
//! tray and the single-instance guard.

mod auto_backup;
mod cleanup_commands;
mod commands;
mod desk_preview;
mod diagnostics;
mod display_watch;
mod dto;
mod dto_map;
mod error;
mod flow_commands;
mod hotkey;
mod icon_commands;
mod outside;
mod overlay;
mod pipe;
mod recovery;
mod review;
mod settings;
mod shell;
mod state;
mod switcher;
mod ui;

use tauri::Manager;

pub use error::{CommandError, ErrorCode};

/// Bring the main window to the front (tray click, second launch), creating it
/// if it was closed. See [`ui`].
pub(crate) fn show_main_window(app: &tauri::AppHandle) {
    ui::show_main(app);
}

pub fn run() {
    // Window placement during restore needs per-monitor DPI awareness.
    cf_windows::init_dpi_awareness();

    let state = match state::AppState::load() {
        Ok(s) => s,
        Err(e) => {
            // Without a config and database location there is nothing to show.
            // The app has no console, so say it on screen.
            eprintln!("ContextFlow could not start: {e:#}");
            cf_windows::message_box(
                "ContextFlow",
                &format!("ContextFlow could not start.\n\n{e:#}"),
                true,
            );
            std::process::exit(1);
        }
    };

    tauri::Builder::default()
        // Registered first so a second launch is caught before anything else runs.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        // Start with Windows (opt-in in Settings): quietly, in the tray.
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .manage(state)
        .setup(|app| {
            shell::build_tray(app.handle())?;
            // The desktop icon and the CLI hand their restores to this process.
            pipe::serve(app.handle(), &app.state::<state::AppState>().paths);
            // The quick-capture shortcut. If another program already owns it, say so
            // instead of failing silently.
            let keys = app.state::<state::AppState>().config().app;
            let status =
                hotkey::register(app.handle(), &keys.capture_hotkey, &keys.switcher_hotkey);
            if let Some(problem) = status.summary() {
                shell::toast(app.handle(), "A shortcut is not available", &problem);
            }
            // The window is only created when it's wanted: not at all when Windows
            // starts ContextFlow at sign-in, so the tray costs almost nothing.
            if !std::env::args().any(|a| a == "--hidden") {
                show_main_window(app.handle());
            }
            // After a restart, offer to bring back the workspace you were in; and keep
            // that restore point fresh while you work.
            recovery::on_start(app.handle());
            recovery::start_checkpoints(app.handle());
            auto_backup::start(app.handle());
            settings::tidy_pictures(app.handle());
            display_watch::start(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::list_workspaces,
            commands::create_workspace,
            commands::list_snapshots,
            commands::get_snapshot,
            desk_preview::get_desk_preview,
            desk_preview::get_desk_pictures,
            settings::set_window_pictures,
            commands::capture_workspace,
            commands::restore_workspace,
            commands::put_windows_back,
            commands::switch_workspace,
            switcher::quick_switch,
            switcher::hide_switcher,
            commands::cancel_restore,
            commands::finish_restore,
            outside::outside_restore,
            icon_commands::create_shortcut,
            icon_commands::get_workspace_icon,
            icon_commands::set_workspace_icon,
            icon_commands::reset_workspace_icon,
            commands::update_workspace,
            commands::list_restore_runs,
            commands::set_save_mode,
            commands::set_workspace_archived,
            icon_commands::get_workspace_shortcuts,
            commands::delete_workspace,
            commands::set_pinned_version,
            commands::delete_snapshot,
            commands::preview_delete_old_snapshots,
            commands::delete_old_snapshots,
            commands::remove_from_workspace,
            commands::get_trust_review,
            commands::approve_workspace,
            cleanup_commands::list_running_apps,
            cleanup_commands::get_cleanup_config,
            cleanup_commands::set_cleanup_config,
            cleanup_commands::preview_cleanup,
            cleanup_commands::run_cleanup_now,
            cleanup_commands::leave_workspace,
            review::discover_capture,
            review::compare_snapshots,
            settings::get_settings,
            settings::get_hotkey_status,
            hotkey::record_hotkey,
            settings::save_settings,
            settings::get_browser_status,
            settings::install_browser_integration,
            settings::remove_browser_integration,
            settings::open_folder,
            settings::backup_now,
            settings::restore_backup,
            auto_backup::get_auto_backup_status,
            settings::export_workspaces,
            settings::import_workspaces,
            settings::verify_data,
            settings::preview_retention,
            settings::apply_retention,
            shell::refresh_tray_menu,
            ui::take_ui_action,
            ui::answer_close_question,
            flow_commands::get_workspace_commands,
            flow_commands::set_workspace_commands,
            flow_commands::get_workspace_env,
            flow_commands::reveal_workspace_env_value,
            flow_commands::set_workspace_env_var,
            flow_commands::remove_workspace_env_var,
            flow_commands::take_resume,
            flow_commands::list_parked,
            flow_commands::list_timeline,
            flow_commands::search_workspaces,
            diagnostics::health_check,
            diagnostics::save_diagnostics,
            overlay::current_toast,
        ])
        .build(tauri::generate_context!())
        .expect("error while starting ContextFlow")
        .run(|app, event| {
            // Keep the tray app alive whenever an overlay (toast/switcher) or a
            // close-to-tray main window closes (code == None). When close_to_tray
            // is off, closing the main window calls app.exit(0) (code == Some(0))
            // directly in ui.rs, and Quit in the tray menu does the same.
            match recovery::exit_step(&event) {
                recovery::ExitStep::StayInTray => {
                    if let tauri::RunEvent::ExitRequested { api, .. } = event {
                        api.prevent_exit();
                    }
                }
                recovery::ExitStep::Quit => {
                    display_watch::stop(app);
                    recovery::on_quit(app);
                    pipe::stop(app);
                }
                recovery::ExitStep::Ending => {
                    display_watch::stop(app);
                    pipe::stop(app);
                }
                recovery::ExitStep::None => {}
            }
        });
}

#[cfg(test)]
mod installer_hook_tests {
    /// NSIS cuts strings off at 1024 characters (NSIS_MAX_STRLEN) when the
    /// installer runs, without an error, so a long PowerShell command in the
    /// hooks would quietly stop working. Measured as NSIS sees it: `$$` is `$`.
    #[test]
    fn every_installer_hook_line_fits_in_an_nsis_string() {
        let hooks = include_str!("../windows/hooks.nsh");
        for (i, line) in hooks.lines().enumerate() {
            let len = line.replace("$$", "$").chars().count();
            assert!(len < 1000, "hooks.nsh line {} is {len} characters", i + 1);
        }
    }
}
