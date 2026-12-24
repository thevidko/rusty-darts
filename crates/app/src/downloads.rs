//! The optional downloads the app offers, and their state on disk.
//!
//! The catalog is compiled in: every entry has a pinned URL and SHA-256,
//! and its licence is recorded in THIRD_PARTY.md. Nothing is downloaded
//! unless the user starts it ([`start`]); the app works without any of it,
//! because a release bundles the small model and the voice packs.
//!
//! This is the backend for the first-run wizard and the settings screen:
//! [`list`] gives each entry with its installed state, [`start`] runs a
//! download on a worker thread with progress events, and the returned
//! [`Handle`] cancels it. Events arrive on the worker thread; forward them
//! to the UI with `slint::invoke_from_event_loop`.

// The wizard and settings UI that call this come in a later step.
#![allow(dead_code, unused_imports)]

use std::path::{Path, PathBuf};

use darts_download::Job;
pub use darts_download::{Error, Event, Handle};
use darts_paths::Layout;

use crate::voice::models::{self, Measured};

/// What a catalog entry installs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Vosk model folder, installed into `<user data>/models`.
    SpeechModel,
    /// A caller voice pack, installed into `<user data>/voices`.
    VoicePack,
}

/// One downloadable item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogEntry {
    /// The folder name inside the zip and on disk; for models also the id
    /// the measurements and settings use.
    pub id: &'static str,
    pub kind: Kind,
    /// Shown to the user.
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    /// Zip size in bytes.
    pub size: u64,
    /// Size once unpacked, in bytes (for "needs X MB"), measured with `du -sb`.
    pub installed_size: u64,
    pub licence: &'static str,
    pub licence_url: &'static str,
    /// A file inside the folder that proves it unpacked.
    pub check_file: &'static str,
}

impl CatalogEntry {
    /// How the model did on the user's own recordings, if measured. The
    /// figures live in `voice::models::MEASURED`, not here.
    pub fn measured(&self) -> Option<&'static Measured> {
        match self.kind {
            Kind::SpeechModel => models::measured(self.id),
            Kind::VoicePack => None,
        }
    }

    fn install_dir(&self, layout: &Layout) -> PathBuf {
        match self.kind {
            Kind::SpeechModel => layout.user_models_dir(),
            Kind::VoicePack => layout.user_voices_dir(),
        }
    }

    fn search_roots(&self, layout: &Layout) -> Vec<PathBuf> {
        match self.kind {
            Kind::SpeechModel => layout.model_roots(),
            Kind::VoicePack => layout.voice_roots(),
        }
    }

    /// The download job for this entry.
    pub fn job(&self, layout: &Layout) -> Job {
        Job {
            id: self.id.to_string(),
            url: self.url.to_string(),
            sha256: self.sha256.to_string(),
            size: Some(self.size),
            root: self.id.to_string(),
            check_file: self.check_file.to_string(),
            downloads_dir: layout.downloads_dir(),
            install_dir: self.install_dir(layout),
        }
    }
}

/// Everything the app can download. Keep in step with THIRD_PARTY.md and
/// `xtask/src/fetch.rs` (the same files, fetched for development).
/// Voice packs have no public host yet; the release bundles both.
pub const CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        id: "vosk-model-small-en-us-0.15",
        kind: Kind::SpeechModel,
        name: "English, small (bundled)",
        url: "https://alphacephei.com/vosk/models/vosk-model-small-en-us-0.15.zip",
        sha256: "30f26242c4eb449f948e42cb302dd7a686cb29a3423a8367f99ff41780942498",
        size: 41_205_931,
        installed_size: 70_899_032,
        licence: "Apache-2.0",
        licence_url: "https://alphacephei.com/vosk/models",
        check_file: "am/final.mdl",
    },
    CatalogEntry {
        id: "vosk-model-en-us-0.22-lgraph",
        kind: Kind::SpeechModel,
        name: "English, large",
        url: "https://alphacephei.com/vosk/models/vosk-model-en-us-0.22-lgraph.zip",
        sha256: "d9838b4aaa82a75c4a17f5aca300eaca129aaab2a7cbf951bafbb500eb9c4334",
        size: 130_557_655,
        installed_size: 214_028_681,
        licence: "Apache-2.0",
        licence_url: "https://alphacephei.com/vosk/models",
        check_file: "am/final.mdl",
    },
];

/// The entry with this id.
pub fn find(id: &str) -> Option<&'static CatalogEntry> {
    CATALOG.iter().find(|e| e.id == id)
}

/// Where an entry is on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installed {
    /// Not on disk.
    No,
    /// An unfinished download of this many bytes; [`start`] resumes it.
    Partial(u64),
    /// Downloaded by the app and verified.
    Downloaded(PathBuf),
    /// Shipped with the release, in `resources/`.
    Bundled(PathBuf),
    /// Found elsewhere (an override folder, `./models` in development, or
    /// copied in by hand).
    Found(PathBuf),
}

impl Installed {
    /// True if the item can be used now.
    pub fn is_usable(&self) -> bool {
        matches!(
            self,
            Installed::Downloaded(_) | Installed::Bundled(_) | Installed::Found(_)
        )
    }
}

/// A catalog entry with its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryState {
    pub entry: &'static CatalogEntry,
    pub installed: Installed,
}

/// Every catalog entry with its installed state, in catalog order.
pub fn list(layout: &Layout) -> Vec<EntryState> {
    CATALOG
        .iter()
        .map(|entry| EntryState {
            entry,
            installed: state(entry, layout),
        })
        .collect()
}

/// The state of one entry.
pub fn state(entry: &CatalogEntry, layout: &Layout) -> Installed {
    let job = entry.job(layout);
    if job.is_installed() {
        return Installed::Downloaded(job.target());
    }
    let bundled = layout.resources_dir();
    for root in entry.search_roots(layout) {
        let dir = root.join(entry.id);
        if dir.join(entry.check_file).is_file() {
            return if bundled.is_some_and(|b| dir.starts_with(b)) {
                Installed::Bundled(dir)
            } else {
                Installed::Found(dir)
            };
        }
    }
    match job.partial_bytes() {
        Some(n) => Installed::Partial(n),
        None => Installed::No,
    }
}

/// Starts (or resumes) downloading `entry`. `sink` gets every event on the
/// worker thread; the last is `Finished`, `Cancelled` or `Failed`.
pub fn start(
    entry: &CatalogEntry,
    layout: &Layout,
    sink: impl FnMut(Event) + Send + 'static,
) -> Handle {
    darts_download::spawn(entry.job(layout), sink)
}

/// Deletes a downloaded item. Bundled and hand-copied folders are never
/// touched.
pub fn remove(entry: &CatalogEntry, layout: &Layout) -> std::io::Result<()> {
    let job = entry.job(layout);
    job.remove_partial()?;
    if job.is_installed() {
        std::fs::remove_dir_all(job.target())?;
    }
    Ok(())
}

/// True if `dir` is inside the release's bundled resources.
pub fn is_bundled(dir: &Path, layout: &Layout) -> bool {
    layout.resources_dir().is_some_and(|r| dir.starts_with(r))
}

#[cfg(test)]
mod tests {
    use super::*;
    use darts_paths::Env;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "rusty-darts-downloads-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn layout(root: &Path) -> Layout {
        Layout::from_env(&Env {
            windows: cfg!(windows),
            xdg_data_home: Some(root.join("data")),
            appdata: Some(root.join("data")),
            home: Some(root.to_path_buf()),
            exe_dir: Some(root.join("app")),
            ..Env::default()
        })
    }

    #[test]
    fn catalog_is_consistent() {
        for e in CATALOG {
            assert_eq!(e.sha256.len(), 64, "{}", e.id);
            assert!(e.sha256.bytes().all(|b| b.is_ascii_hexdigit()), "{}", e.id);
            assert!(e.url.starts_with("https://"), "{}", e.id);
            assert!(e.url.ends_with(&format!("{}.zip", e.id)), "{}", e.id);
            assert!(e.size > 0 && e.installed_size >= e.size, "{}", e.id);
            if e.kind == Kind::SpeechModel {
                assert!(e.measured().is_some(), "{} has measurements", e.id);
            }
        }
        assert!(find(models::DEFAULT_MODEL).is_some());
        assert!(find("nope").is_none());
        let mut ids: Vec<_> = CATALOG.iter().map(|e| e.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), CATALOG.len());
    }

    #[test]
    fn job_targets_the_user_data_folder() {
        let root = scratch("job");
        let l = layout(&root);
        let job = find("vosk-model-en-us-0.22-lgraph").unwrap().job(&l);
        assert_eq!(job.install_dir, root.join("data/rusty-darts/models"));
        assert_eq!(job.downloads_dir, root.join("data/rusty-darts/downloads"));
        assert_eq!(job.root, "vosk-model-en-us-0.22-lgraph");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn states() {
        let root = scratch("states");
        let l = layout(&root);
        let small = find("vosk-model-small-en-us-0.15").unwrap();
        let large = find("vosk-model-en-us-0.22-lgraph").unwrap();
        let fake = |dir: &Path| {
            std::fs::create_dir_all(dir.join("am")).unwrap();
            std::fs::write(dir.join("am/final.mdl"), b"").unwrap();
        };

        // A release bundles the small model.
        let bundled = root.join("app/resources/models").join(small.id);
        fake(&bundled);
        assert_eq!(state(small, &l), Installed::Bundled(bundled.clone()));
        assert!(is_bundled(&bundled, &l));

        // A download in progress.
        let job = large.job(&l);
        std::fs::create_dir_all(&job.downloads_dir).unwrap();
        std::fs::write(job.part_path(), vec![0u8; 1234]).unwrap();
        assert_eq!(state(large, &l), Installed::Partial(1234));

        // A finished download (marker present) wins over everything.
        fake(&job.target());
        std::fs::write(
            job.target().join(darts_download::MARKER),
            format!("{}\n", large.sha256),
        )
        .unwrap();
        assert_eq!(state(large, &l), Installed::Downloaded(job.target()));
        let listed = list(&l);
        assert_eq!(listed.len(), CATALOG.len());
        assert!(listed.iter().all(|s| s.installed.is_usable()));

        // Removing deletes the download and the part, not the bundle.
        remove(large, &l).unwrap();
        remove(small, &l).unwrap();
        assert_eq!(state(large, &l), Installed::No);
        assert!(bundled.join("am/final.mdl").is_file());
        let _ = std::fs::remove_dir_all(root);
    }
}
