//! How this copy of the app was installed, and installing an update.
//!
//! # Release marker
//!
//! `cargo xtask dist` writes `resources/RELEASE` into every release folder:
//! one line, `rusty-darts <version> <platform>`. Without it (a `cargo run`
//! or any development build) the app never replaces its own files; it only
//! shows the notice with a link.
//!
//! # Windows
//!
//! An installed copy has Inno Setup's `unins000.exe` beside the exe. The
//! verified installer is started with [`installer_args`] and the app exits;
//! the installer closes anything still running, installs over the same
//! AppId and starts the new version (its `[Run]` entry for `/AUTOUPDATE=1`).
//!
//! - Per-user install (the default, `%LOCALAPPDATA%\Programs`): the folder
//!   is writable, the installer runs with `/CURRENTUSER`, no prompt.
//! - All-users install (Program Files): the folder is not writable. The
//!   installer runs with `/ALLUSERS` and asks for elevation itself, so
//!   Windows shows a UAC prompt. If the user declines, nothing changes and
//!   the notice comes back at the next start.
//! - A portable folder (no uninstaller): notice and link only.
//!
//! # Linux
//!
//! The unpacked release folder is replaced only if the user can write to
//! it and to its parent. The archive is unpacked into a sibling staging
//! folder, checked, and swapped in by two renames (`<dir>` → `<dir>.old`,
//! staged → `<dir>`); if the second rename fails the first is undone. The
//! app then `exec`s the new binary at the same path. [`cleanup`] removes
//! `<dir>.old` at the next start. Anything else (not writable, a system
//! package, a development build) gets the notice and the link only.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use semver::Version;

use crate::Platform;

/// Name of the release marker inside `resources/`.
pub const RELEASE_MARKER: &str = "RELEASE";
/// Inno Setup's uninstaller, present in an installed copy.
pub const INNO_UNINSTALLER: &str = "unins000.exe";
/// Suffix of the previous folder kept during a Linux swap.
pub const OLD_SUFFIX: &str = ".old";
/// Prefix of the Linux staging folder (a sibling of the install folder).
pub const STAGING_PREFIX: &str = ".rusty-darts-update-";

/// The marker's content for a version and platform.
pub fn marker_line(version: &Version, platform: Platform) -> String {
    format!("rusty-darts {version} {}", platform.token())
}

/// How an update can be applied to this copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// An Inno Setup install. `all_users` when the folder is not writable
    /// (Program Files): the installer will ask for elevation.
    WindowsInstaller { app_dir: PathBuf, all_users: bool },
    /// A writable, unpacked Linux release folder.
    LinuxFolder { dir: PathBuf },
    /// Only show the notice with a link; the reason is for the user.
    NoticeOnly(String),
}

/// Decides how this copy can be updated, from the folder of the running
/// executable.
pub fn detect(exe_dir: Option<&Path>, version: &Version, platform: Option<Platform>) -> Mode {
    let Some(platform) = platform else {
        return Mode::NoticeOnly("Automatic updates are not available on this system.".into());
    };
    let Some(dir) = exe_dir else {
        return Mode::NoticeOnly("The app's folder is unknown.".into());
    };
    let marker = dir.join(darts_paths::RESOURCES_DIR).join(RELEASE_MARKER);
    match fs::read_to_string(&marker) {
        Ok(s) if s.trim() == marker_line(version, platform) => {}
        Ok(_) => {
            return Mode::NoticeOnly(
                "This copy's release marker does not match the running version.".into(),
            );
        }
        Err(_) => {
            return Mode::NoticeOnly(
                "This is a development build; it never replaces its own files.".into(),
            );
        }
    }
    let writable = is_writable(dir);
    match platform {
        Platform::WindowsX64 => {
            if dir.join(INNO_UNINSTALLER).is_file() {
                Mode::WindowsInstaller {
                    app_dir: dir.to_path_buf(),
                    all_users: !writable,
                }
            } else {
                Mode::NoticeOnly(
                    "This is a portable copy (not installed); download the new version from the release page."
                        .into(),
                )
            }
        }
        Platform::LinuxX64 => {
            let parent_writable = dir.parent().is_some_and(is_writable);
            if writable && parent_writable {
                Mode::LinuxFolder {
                    dir: dir.to_path_buf(),
                }
            } else {
                Mode::NoticeOnly(format!(
                    "You cannot write to {}; download the new version from the release page.",
                    dir.display()
                ))
            }
        }
    }
}

/// True if a file can be created (and removed) in `dir`.
pub fn is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".rusty-darts-write-test-{}", std::process::id()));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(f) => {
            drop(f);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// The Inno Setup command line for a silent update.
///
/// `/AUTOUPDATE=1` makes the script start the app when it is done (a
/// normal install keeps its "Launch" checkbox instead). `/LOG` writes
/// a log beside the installer for diagnosis.
pub fn installer_args(all_users: bool, log: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "/VERYSILENT",
        "/SUPPRESSMSGBOXES",
        "/NORESTART",
        "/CLOSEAPPLICATIONS",
        "/NOCANCEL",
        "/AUTOUPDATE=1",
        if all_users {
            "/ALLUSERS"
        } else {
            "/CURRENTUSER"
        },
    ]
    .iter()
    .map(OsString::from)
    .collect();
    let mut log_arg = OsString::from("/LOG=");
    log_arg.push(log.as_os_str());
    args.push(log_arg);
    args
}

/// Starts the installer and returns at once; the app must exit next.
pub fn launch_installer(setup: &Path, all_users: bool) -> io::Result<()> {
    let log = setup.with_extension("log");
    std::process::Command::new(setup)
        .args(installer_args(all_users, &log))
        .spawn()
        .map(drop)
}

/// The staging folder for a Linux install folder.
pub fn staging_dir(install: &Path) -> Option<PathBuf> {
    let name = install.file_name()?.to_string_lossy().into_owned();
    Some(install.with_file_name(format!("{STAGING_PREFIX}{name}")))
}

/// The folder the previous version is moved to during a swap.
pub fn old_dir(install: &Path) -> PathBuf {
    let mut name = install.file_name().unwrap_or_default().to_os_string();
    name.push(OLD_SUFFIX);
    install.with_file_name(name)
}

/// Unpacks a release `.tar.gz` into `staging` and returns the release
/// folder inside it. Every entry must be a plain file or folder under the
/// single expected top folder: no absolute paths, `..`, links or devices.
pub fn unpack_tarball(
    archive: &Path,
    staging: &Path,
    top: &str,
    version: &Version,
    platform: Platform,
) -> Result<PathBuf, String> {
    let _ = fs::remove_dir_all(staging);
    fs::create_dir_all(staging).map_err(|e| format!("cannot create {}: {e}", staging.display()))?;
    let file = fs::File::open(archive).map_err(|e| format!("cannot open the archive: {e}"))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(io::BufReader::new(file)));
    let entries = tar.entries().map_err(|e| format!("bad archive: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("bad archive: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("bad archive: {e}"))?
            .into_owned();
        let raw = path.display().to_string();
        if path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(format!("unsafe path {raw:?} in the archive"));
        }
        let clean: PathBuf = path
            .components()
            .filter(|c| matches!(c, Component::Normal(_)))
            .collect();
        if clean.as_os_str().is_empty() {
            continue; // "./"
        }
        if clean.components().next() != Some(Component::Normal(top.as_ref())) {
            return Err(format!("{raw:?} is outside {top}/"));
        }
        let kind = entry.header().entry_type();
        let out = staging.join(&clean);
        if kind.is_dir() {
            fs::create_dir_all(&out)
                .map_err(|e| format!("cannot create {}: {e}", out.display()))?;
        } else if kind.is_file() {
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
            }
            entry
                .unpack(&out)
                .map_err(|e| format!("cannot unpack {raw}: {e}"))?;
        } else if matches!(
            kind,
            tar::EntryType::XGlobalHeader | tar::EntryType::XHeader
        ) {
            continue;
        } else {
            return Err(format!("{raw:?} is not a plain file or folder"));
        }
    }
    let unpacked = staging.join(top);
    if !unpacked.join(platform.exe_name()).is_file() {
        return Err(format!("{top}/{} is missing", platform.exe_name()));
    }
    let marker = unpacked
        .join(darts_paths::RESOURCES_DIR)
        .join(RELEASE_MARKER);
    match fs::read_to_string(&marker) {
        Ok(s) if s.trim() == marker_line(version, platform) => Ok(unpacked),
        _ => Err(format!(
            "{top}/resources/{RELEASE_MARKER} is missing or names another version"
        )),
    }
}

/// Replaces `install` with `staged`: `install` → `install.old`, then
/// `staged` → `install`. If the second step fails, the first is undone and
/// `install` is as before.
pub fn swap_in(staged: &Path, install: &Path) -> Result<(), String> {
    let old = old_dir(install);
    if old.exists() {
        if !old
            .join(darts_paths::RESOURCES_DIR)
            .join(RELEASE_MARKER)
            .is_file()
        {
            return Err(format!(
                "{} exists and is not an earlier Rusty Darts; move it away and try again",
                old.display()
            ));
        }
        fs::remove_dir_all(&old)
            .map_err(|e| format!("cannot remove the leftover {}: {e}", old.display()))?;
    }
    fs::rename(install, &old)
        .map_err(|e| format!("cannot move {} aside: {e}", install.display()))?;
    if let Err(e) = fs::rename(staged, install) {
        return match fs::rename(&old, install) {
            Ok(()) => Err(format!(
                "cannot move the new version into place ({e}); the current version was kept"
            )),
            Err(e2) => Err(format!(
                "cannot move the new version into place ({e}) nor restore the current one ({e2}); \
                 it is in {}",
                old.display()
            )),
        };
    }
    Ok(())
}

/// Removes what an earlier update left behind: `<dir>.old` and the
/// staging folder next to the running copy's folder, and downloaded update
/// files for versions up to `current` (a newer partial download is kept so
/// it can resume). Safe to call at every start; errors are ignored.
pub fn cleanup(exe_dir: Option<&Path>, download_dir: &Path, current: &Version) {
    // Only folders that carry a release marker are ours to delete: never
    // touch `/usr/bin.old` because the app happens to run from /usr/bin.
    let is_release = |d: &Path| {
        d.join(darts_paths::RESOURCES_DIR)
            .join(RELEASE_MARKER)
            .is_file()
    };
    if let Some(dir) = exe_dir.filter(|d| is_release(d)) {
        let old = old_dir(dir);
        if old.is_dir() && is_release(&old) {
            let _ = fs::remove_dir_all(&old);
        }
        if let Some(staging) = staging_dir(dir)
            && staging.is_dir()
            && fs::read_dir(&staging)
                .into_iter()
                .flatten()
                .flatten()
                .all(|e| is_release(&e.path()))
        {
            let _ = fs::remove_dir_all(&staging);
        }
    }
    let Ok(entries) = fs::read_dir(download_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if file_version(&name).is_some_and(|v| &v <= current) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The version in an update file name, `rusty-darts-<version>-<os>-...`.
fn file_version(name: &str) -> Option<Version> {
    let rest = name.strip_prefix("rusty-darts-")?;
    let end = rest.find("-linux-").or_else(|| rest.find("-windows-"))?;
    Version::parse(&rest[..end]).ok()
}

/// Starts `exe` with this process's arguments. On Unix this replaces the
/// process and returns only on failure; elsewhere it starts a new process
/// and the caller exits.
pub fn relaunch(exe: &Path) -> io::Result<()> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(std::process::Command::new(exe).args(args).exec())
    }
    #[cfg(not(unix))]
    {
        std::process::Command::new(exe).args(args).spawn().map(drop)
    }
}
