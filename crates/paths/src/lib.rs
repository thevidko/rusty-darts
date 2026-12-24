//! Where Rusty Darts keeps user data and where it finds the resources it
//! ships with. Every other crate asks this one, so the layout is decided in
//! one place.
//!
//! # User data
//!
//! | Platform | Folder |
//! |---|---|
//! | Linux and other Unix | `$XDG_DATA_HOME/rusty-darts`, else `~/.local/share/rusty-darts` |
//! | Windows | `%APPDATA%\rusty-darts`, else `%USERPROFILE%\AppData\Roaming\rusty-darts` |
//!
//! It holds the database (`darts.db`), user voice packs (`voices/`),
//! downloaded speech models (`models/`) and unfinished downloads
//! (`downloads/`). A relative `XDG_DATA_HOME` is ignored, as the XDG spec
//! asks. If no variable is set at all, `./rusty-darts` is used.
//!
//! # Bundled resources
//!
//! A release (the Windows install folder or the unpacked Linux archive)
//! has a `resources/` folder next to the executable:
//!
//! ```text
//! rusty-darts(.exe)
//! resources/
//!   models/<model id>/        the small English Vosk model
//!   voices/<pack id>/         caller voice packs
//!   vosk/                     libvosk.so, or libvosk.dll and its MinGW DLLs
//! ```
//!
//! # Search order
//!
//! Models, voice packs and the Vosk library are each searched, first match
//! by name winning:
//!
//! 1. the environment override (`RUSTY_DARTS_MODELS`, `RUSTY_DARTS_VOICES`;
//!    one or more folders, separated like `PATH`),
//! 2. the user data folder (where downloads and the user's own packs go),
//! 3. the bundled resources,
//! 4. `./models` (development checkouts; models and the library only).
//!
//! Nothing here touches the file system: a folder that does not exist is
//! simply skipped by whoever searches it. That keeps the logic testable
//! with injected roots ([`Env`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Folder name under the platform data directory.
pub const APP_DIR: &str = "rusty-darts";
/// Folder next to the executable that holds bundled resources.
pub const RESOURCES_DIR: &str = "resources";
/// Extra model (and Vosk library) folders, searched first.
pub const ENV_MODELS: &str = "RUSTY_DARTS_MODELS";
/// Extra voice pack folders, searched first.
pub const ENV_VOICES: &str = "RUSTY_DARTS_VOICES";
/// Database file name inside the data folder.
pub const DATABASE_FILE: &str = "darts.db";

/// The inputs the layout is computed from. [`Env::current`] reads the real
/// process environment; tests build one by hand.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Env {
    /// Use the Windows rules for the data folder.
    pub windows: bool,
    pub xdg_data_home: Option<PathBuf>,
    pub home: Option<PathBuf>,
    /// `%APPDATA%` (Windows only).
    pub appdata: Option<PathBuf>,
    /// `%USERPROFILE%` (Windows only).
    pub userprofile: Option<PathBuf>,
    /// The folder containing the running executable.
    pub exe_dir: Option<PathBuf>,
    /// The raw value of [`ENV_MODELS`].
    pub models: Option<OsString>,
    /// The raw value of [`ENV_VOICES`].
    pub voices: Option<OsString>,
}

impl Env {
    /// The current process environment.
    pub fn current() -> Env {
        let var = |key: &str| std::env::var_os(key).filter(|v| !v.is_empty());
        Env {
            windows: cfg!(windows),
            xdg_data_home: var("XDG_DATA_HOME").map(PathBuf::from),
            home: var("HOME").map(PathBuf::from),
            appdata: var("APPDATA").map(PathBuf::from),
            userprofile: var("USERPROFILE").map(PathBuf::from),
            exe_dir: std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf)),
            models: var(ENV_MODELS),
            voices: var(ENV_VOICES),
        }
    }
}

/// The resolved folders. Cheap to compute; call [`Layout::current`]
/// whenever needed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    data: PathBuf,
    resources: Option<PathBuf>,
    models_override: Vec<PathBuf>,
    voices_override: Vec<PathBuf>,
}

impl Layout {
    /// The layout for the current process.
    pub fn current() -> Layout {
        Layout::from_env(&Env::current())
    }

    pub fn from_env(env: &Env) -> Layout {
        let split = |v: &Option<OsString>| -> Vec<PathBuf> {
            v.as_ref()
                .map(|v| std::env::split_paths(v).collect::<Vec<_>>())
                .unwrap_or_default()
                .into_iter()
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        };
        Layout {
            data: platform_data_dir(env).join(APP_DIR),
            resources: env.exe_dir.as_ref().map(|d| d.join(RESOURCES_DIR)),
            models_override: split(&env.models),
            voices_override: split(&env.voices),
        }
    }

    /// The app's user data folder, e.g. `~/.local/share/rusty-darts`.
    pub fn data_dir(&self) -> &Path {
        &self.data
    }

    /// The default database file.
    pub fn database(&self) -> PathBuf {
        self.data.join(DATABASE_FILE)
    }

    /// Where downloaded speech models are installed.
    pub fn user_models_dir(&self) -> PathBuf {
        self.data.join("models")
    }

    /// Where user voice packs live (installed by xtask, copied in by the
    /// user or downloaded).
    pub fn user_voices_dir(&self) -> PathBuf {
        self.data.join("voices")
    }

    /// Where unfinished downloads (`.part` files) are kept between runs.
    pub fn downloads_dir(&self) -> PathBuf {
        self.data.join("downloads")
    }

    /// `resources/` next to the executable, if the executable is known.
    /// It may not exist (a development build).
    pub fn resources_dir(&self) -> Option<&Path> {
        self.resources.as_deref()
    }

    /// Folders to search for speech models, in order.
    pub fn model_roots(&self) -> Vec<PathBuf> {
        let mut roots = self.models_override.clone();
        roots.push(self.user_models_dir());
        if let Some(r) = &self.resources {
            roots.push(r.join("models"));
        }
        roots.push(PathBuf::from("models"));
        dedup(roots)
    }

    /// Folders to search for the Vosk library, in order. The library is
    /// looked for directly in each folder or one folder down.
    pub fn vosk_roots(&self) -> Vec<PathBuf> {
        let mut roots = self.models_override.clone();
        roots.push(self.user_models_dir());
        if let Some(r) = &self.resources {
            roots.push(r.join("vosk"));
        }
        roots.push(PathBuf::from("models"));
        dedup(roots)
    }

    /// Folders to search for voice packs, in order.
    pub fn voice_roots(&self) -> Vec<PathBuf> {
        let mut roots = self.voices_override.clone();
        roots.push(self.user_voices_dir());
        if let Some(r) = &self.resources {
            roots.push(r.join("voices"));
        }
        dedup(roots)
    }
}

/// The platform data directory (without [`APP_DIR`]).
fn platform_data_dir(env: &Env) -> PathBuf {
    let absolute = |p: &Option<PathBuf>| p.clone().filter(|p| is_absolute(p, env.windows));
    if env.windows {
        if let Some(d) = absolute(&env.appdata) {
            return d;
        }
        if let Some(d) = absolute(&env.userprofile) {
            return d.join("AppData").join("Roaming");
        }
        return PathBuf::from(".");
    }
    if let Some(d) = absolute(&env.xdg_data_home) {
        return d;
    }
    match &env.home {
        Some(home) if !home.as_os_str().is_empty() => home.join(".local").join("share"),
        _ => PathBuf::from("."),
    }
}

/// Whether `p` is absolute under the Unix or the Windows rules, decided
/// from the text so both can be tested on either platform (`std` thinks
/// `C:\x` is relative on Linux and `/x` relative on Windows).
fn is_absolute(p: &Path, windows: bool) -> bool {
    let s = p.as_os_str().to_string_lossy();
    if !windows {
        return s.starts_with('/');
    }
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || s.starts_with(r"\\")
}

fn dedup(roots: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::with_capacity(roots.len());
    for r in roots {
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linux() -> Env {
        Env {
            windows: false,
            home: Some("/home/u".into()),
            exe_dir: Some("/opt/rusty-darts".into()),
            ..Env::default()
        }
    }

    #[test]
    fn linux_data_dir_follows_xdg() {
        let l = Layout::from_env(&linux());
        assert_eq!(l.data_dir(), Path::new("/home/u/.local/share/rusty-darts"));
        assert_eq!(
            l.database(),
            PathBuf::from("/home/u/.local/share/rusty-darts/darts.db")
        );

        let xdg = Env {
            xdg_data_home: Some("/x/data".into()),
            ..linux()
        };
        assert_eq!(
            Layout::from_env(&xdg).data_dir(),
            Path::new("/x/data/rusty-darts")
        );

        let relative = Env {
            xdg_data_home: Some("relative".into()),
            ..linux()
        };
        assert_eq!(
            Layout::from_env(&relative).data_dir(),
            Path::new("/home/u/.local/share/rusty-darts"),
            "a relative XDG_DATA_HOME is ignored"
        );

        let nothing = Env::default();
        assert_eq!(
            Layout::from_env(&nothing).data_dir(),
            Path::new("./rusty-darts")
        );
    }

    #[test]
    fn windows_data_dir_uses_appdata() {
        let env = Env {
            windows: true,
            // Ignored on Windows even when set (e.g. by MSYS).
            xdg_data_home: Some("/x/data".into()),
            appdata: Some(r"C:\Users\Jiří\AppData\Roaming".into()),
            userprofile: Some(r"C:\Users\Jiří".into()),
            ..Env::default()
        };
        assert_eq!(
            Layout::from_env(&env).data_dir(),
            Path::new(r"C:\Users\Jiří\AppData\Roaming").join("rusty-darts")
        );
        let no_appdata = Env {
            appdata: None,
            ..env.clone()
        };
        assert_eq!(
            Layout::from_env(&no_appdata).data_dir(),
            Path::new(r"C:\Users\Jiří")
                .join("AppData")
                .join("Roaming")
                .join("rusty-darts")
        );
        assert!(is_absolute(Path::new(r"\\server\share"), true));
        assert!(!is_absolute(Path::new(r"relative\x"), true));
        assert!(!is_absolute(Path::new("C:"), true));
    }

    #[test]
    fn search_order_override_user_bundled_dev() {
        let env = Env {
            models: Some(std::env::join_paths(["/m1", "/m2"]).unwrap()),
            voices: Some(OsString::from("/v1")),
            ..linux()
        };
        let l = Layout::from_env(&env);
        let data = PathBuf::from("/home/u/.local/share/rusty-darts");
        assert_eq!(
            l.model_roots(),
            [
                PathBuf::from("/m1"),
                PathBuf::from("/m2"),
                data.join("models"),
                PathBuf::from("/opt/rusty-darts/resources/models"),
                PathBuf::from("models"),
            ]
        );
        assert_eq!(
            l.vosk_roots(),
            [
                PathBuf::from("/m1"),
                PathBuf::from("/m2"),
                data.join("models"),
                PathBuf::from("/opt/rusty-darts/resources/vosk"),
                PathBuf::from("models"),
            ]
        );
        assert_eq!(
            l.voice_roots(),
            [
                PathBuf::from("/v1"),
                data.join("voices"),
                PathBuf::from("/opt/rusty-darts/resources/voices"),
            ]
        );
        assert_eq!(l.downloads_dir(), data.join("downloads"));
        assert_eq!(
            l.resources_dir(),
            Some(Path::new("/opt/rusty-darts/resources"))
        );
    }

    #[test]
    fn without_exe_or_overrides() {
        let env = Env {
            exe_dir: None,
            models: Some(OsString::new()),
            ..linux()
        };
        let l = Layout::from_env(&env);
        assert_eq!(l.resources_dir(), None);
        assert_eq!(
            l.model_roots(),
            [
                PathBuf::from("/home/u/.local/share/rusty-darts/models"),
                PathBuf::from("models")
            ]
        );
        assert_eq!(
            l.voice_roots(),
            [PathBuf::from("/home/u/.local/share/rusty-darts/voices")]
        );
    }

    #[test]
    fn duplicates_are_dropped() {
        let env = Env {
            models: Some(OsString::from("models")),
            ..linux()
        };
        let roots = Layout::from_env(&env).model_roots();
        assert_eq!(roots.first(), Some(&PathBuf::from("models")));
        assert_eq!(
            roots.iter().filter(|r| *r == Path::new("models")).count(),
            1
        );
    }

    #[test]
    fn current_env_resolves() {
        let l = Layout::current();
        assert!(l.data_dir().ends_with(APP_DIR));
        assert!(l.resources_dir().is_some(), "the test binary has a path");
    }
}
