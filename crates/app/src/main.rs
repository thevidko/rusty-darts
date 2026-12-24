//! Rusty Darts: the desktop app.

// A release build on Windows is a GUI program: no console window. Debug
// builds keep the console for stderr logging; Linux is unaffected.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod bots;
mod caller;
mod demo;
mod demo_history;
mod downloads;
mod export;
mod headless;
mod input;
mod layout;
mod main_profile;
mod prefs;
mod profile_ui;
mod rust_edge;
mod session;
mod stats_screen;
mod stats_view;
mod updates;
mod view;
mod visit_flow;
mod voice;
mod wizard;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use darts_storage::Store;
use slint::ComponentHandle;

slint::include_modules!();

/// The database, and its file (`None` when nothing is saved this session).
fn open_store() -> (Store, Option<PathBuf>) {
    let path = std::env::var_os("RUSTY_DARTS_DB")
        .map(PathBuf::from)
        .unwrap_or_else(darts_storage::default_path);
    match Store::open(&path) {
        Ok(s) => (s, Some(path)),
        Err(e) => {
            // Keep the app usable; nothing is saved this session.
            eprintln!(
                "rusty-darts: could not open {}: {e:#}. Matches will not be saved this session.",
                path.display()
            );
            (Store::open_in_memory().expect("in-memory database"), None)
        }
    }
}

fn main() -> anyhow::Result<()> {
    let demo = std::env::var("RUSTY_DARTS_SCREEN").ok();
    if demo.is_none() {
        // The previous folder of a Linux self-update, finished downloads.
        darts_update::cleanup_after_update();
    }
    let (store, db_path) = if demo.is_some() {
        (Store::open_in_memory()?, None)
    } else {
        open_store()
    };

    // Off-screen rendering for visual checks: the platform must be set
    // before the window exists.
    let headless = demo.as_ref().and_then(|_| headless::from_env());
    if let Some(h) = &headless {
        h.install()?;
    }

    let ui = AppWindow::new()?;
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    let shared = Rc::new(RefCell::new(app::App::new(store)));
    {
        let mut a = shared.borrow_mut();
        a.system_dark = ui.get_system_dark();
        if demo.is_some() {
            match std::env::var("RUSTY_DARTS_THEME").as_deref() {
                Ok("light") => a.prefs.theme = prefs::ThemeMode::Light,
                Ok("dark") => a.prefs.theme = prefs::ThemeMode::Dark,
                _ => {}
            }
            a.prefs.reduced_motion = std::env::var_os("RUSTY_DARTS_REDUCED").is_some();
            match std::env::var("RUSTY_DARTS_STYLE").as_deref() {
                Ok("scoreboard") => a.prefs.game_style = prefs::GameStyle::Scoreboard,
                Ok("rust") => a.prefs.game_style = prefs::GameStyle::Rust,
                _ => {}
            }
        }
        app::apply_theme(&ui, &mut a);
    }
    app::wire(&ui, &shared);

    match demo {
        Some(screen) => {
            demo::run(&ui, &shared, &screen)?;
            if std::env::var_os("RUSTY_DARTS_KEYS").is_some() {
                // Scripted keys show real timing: banners come and go.
                shared.borrow_mut().freeze = false;
            }
            if let Some(h) = headless {
                return h.run(&ui, &shared);
            }
            demo::schedule_snapshot(&ui);
        }
        None => {
            // Scripted runs (crash-resume checks) never open the audio
            // devices; without the caller, announcements are silent.
            let scripted = std::env::var_os("RUSTY_DARTS_SCRIPT").is_some();
            if !scripted && std::env::var_os("RUSTY_DARTS_NO_CALLER").is_none() {
                // Before voice: the voice thread takes the caller's gate.
                caller::start(&ui, &shared);
            }
            if !scripted && std::env::var_os("RUSTY_DARTS_NO_VOICE").is_none() {
                voice::ui::start(&ui, &shared);
            }
            if !scripted {
                // Updates from GitHub Releases (AGENTS.md): in the
                // background, at most once a day, no user data.
                updates::start(&ui, &shared, db_path);
            }
            {
                let mut a = shared.borrow_mut();
                // Once the window exists, so the compositor sees the request.
                let mode = a.prefs.window_mode;
                let weak = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade() {
                        app::apply_window_mode(&ui, mode);
                    }
                });
                app::show_home(&ui, &mut a);
                // First start: the setup wizard (never in scripted runs).
                if !scripted && wizard::should_show_now(&a.store) {
                    wizard::open(&ui, &mut a, true);
                }
            }
            if let Ok(script) = std::env::var("RUSTY_DARTS_SCRIPT") {
                demo::run_script(&ui, &shared, &script)?;
                demo::schedule_snapshot(&ui);
            }
        }
    }
    ui.run()?;
    // "Restart to update" ends the event loop; finish the update now.
    let after = shared.borrow_mut().update.after.take();
    updates::finish(after);
    Ok(())
}
