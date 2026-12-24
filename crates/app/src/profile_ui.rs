//! Players screen: exporting and importing player profiles.

use std::path::{Path, PathBuf};

use darts_core::event::PlayerId;
use darts_storage::StoreError;
use darts_storage::profile::{
    ImportReport, PROFILE_EXTENSION, ProfileError, parse_profile, profile_json,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::app::{App, date_text};
use crate::export::{export_dir, free_path, iso_date, name_slug};
use crate::session::now;
use crate::{AppWindow, ImportFile, Strings};

/// Import panel state on the Players screen.
#[derive(Debug, Default, Clone)]
pub struct ProfileState {
    pub import_open: bool,
    /// The last export or import result, and whether it is an error.
    pub note: Option<(String, bool)>,
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

/// Profile files in `dir`, newest first.
pub fn profile_files(dir: &Path) -> Vec<(PathBuf, std::time::SystemTime)> {
    let mut files: Vec<(PathBuf, std::time::SystemTime)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .ends_with(&format!(".{PROFILE_EXTENSION}"))
        })
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?)))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    files
}

pub fn push(ui: &AppWindow, app: &App) {
    ui.set_pl_import_open(app.profiles.import_open);
    let (note, error) = app.profiles.note.clone().unwrap_or_default();
    ui.set_pl_note(ss(note));
    ui.set_pl_note_error(error);
    let dir = export_dir();
    ui.set_pl_import_dir(ss(dir.display().to_string()));
    let files: Vec<ImportFile> = if app.profiles.import_open {
        profile_files(&dir)
            .into_iter()
            .take(8)
            .map(|(path, modified)| {
                let ms = modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as i64);
                ImportFile {
                    path: ss(path.display().to_string()),
                    name: ss(path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()),
                    date: ss(date_text(ui, ms)),
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    ui.set_pl_import_files(ModelRc::new(VecModel::from(files)));
}

pub fn export(ui: &AppWindow, app: &mut App, id: &str) {
    let Ok(id) = id.parse::<PlayerId>() else {
        return;
    };
    let s = ui.global::<Strings>();
    let result = (|| -> anyhow::Result<(String, PathBuf)> {
        let profile = app.store.export_profile(id, now())?;
        let name = profile
            .players
            .first()
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let stem = format!("{}-{}", name_slug(&name), iso_date(now()));
        let path = free_path(&export_dir(), &stem, PROFILE_EXTENSION);
        std::fs::write(&path, profile_json(&profile))?;
        Ok((name, path))
    })();
    app.profiles.note = Some(match result {
        Ok((name, path)) => (
            s.invoke_profile_saved(ss(name), ss(path.display().to_string()))
                .to_string(),
            false,
        ),
        Err(e) => (
            s.invoke_profile_save_failed(ss(e.to_string())).to_string(),
            true,
        ),
    });
    push(ui, app);
}

pub fn set_import_open(ui: &AppWindow, app: &mut App, open: bool) {
    app.profiles.import_open = open;
    if open {
        app.profiles.note = None;
    }
    push(ui, app);
}

/// The words for an import that failed.
fn failure_text(s: &Strings<'_>, e: &anyhow::Error) -> String {
    if let Some(p) = e.downcast_ref::<ProfileError>() {
        return match p {
            ProfileError::NotAProfile => s.get_import_not_profile().to_string(),
            ProfileError::TooNew { .. } => s.get_import_too_new().to_string(),
            ProfileError::Damaged(_) | ProfileError::BadMatch { .. } => {
                s.get_import_damaged().to_string()
            }
            ProfileError::Conflict(_) => s.get_import_conflict().to_string(),
        };
    }
    if e.downcast_ref::<StoreError>().is_some() || e.downcast_ref::<std::io::Error>().is_some() {
        return s.invoke_import_failed(ss(e.to_string())).to_string();
    }
    s.invoke_import_failed(ss(format!("{e:#}"))).to_string()
}

fn report_text(s: &Strings<'_>, r: &ImportReport) -> String {
    if r.changed_nothing() {
        return s.get_import_nothing_new().to_string();
    }
    let mut text = s
        .invoke_import_done(
            r.players_added.len() as i32,
            r.players_reused.len() as i32,
            r.matches_added as i32,
            r.matches_extended as i32,
            r.matches_skipped as i32,
        )
        .to_string();
    for (from, to) in &r.renamed {
        text.push(' ');
        text.push_str(&s.invoke_import_renamed(ss(from), ss(to)));
    }
    text
}

pub fn import(ui: &AppWindow, app: &mut App, path: &str) {
    let s = ui.global::<Strings>();
    let path = path.trim();
    if path.is_empty() {
        return;
    }
    let result = std::fs::read_to_string(path)
        .map_err(anyhow::Error::from)
        .and_then(|text| parse_profile(&text).map_err(anyhow::Error::from))
        .and_then(|profile| app.store.import_profile(&profile));
    app.profiles.note = Some(match result {
        Ok(report) => {
            app.profiles.import_open = false;
            (report_text(&s, &report), false)
        }
        Err(e) => (failure_text(&s, &e), true),
    });
    crate::app::refresh_players(ui, app);
    push(ui, app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_files_newest_first_and_only_profiles() {
        let dir = std::env::temp_dir().join(format!("rd-profiles-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.dartsprofile.json"), "{}").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("b.dartsprofile.json"), "{}").unwrap();
        std::fs::write(dir.join("c.csv"), "").unwrap();
        let names: Vec<String> = profile_files(&dir)
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["b.dartsprofile.json", "a.dartsprofile.json"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
