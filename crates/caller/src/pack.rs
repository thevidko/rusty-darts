//! Voice packs on disk: the manifest, discovery, validation and the
//! fallback chain from the chosen pack to the default pack to text.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::phrase::Phrase;

/// The folder under the user data directory that holds the app's data.
pub const APP_DIR: &str = "rusty-darts";
/// The manifest file in every pack folder.
pub const MANIFEST: &str = "pack.toml";
/// The pack used when none is chosen, and for any file the chosen pack lacks.
/// British English, female (Piper `en_GB-cori-medium`): of the two shipped
/// voices, the one a speech recogniser understood best (Vosk small en-US
/// recognised all of its possible scores, against 96.5% for the male voice).
pub const DEFAULT_PACK_ID: &str = "en-gb-cori";

/// `pack.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackManifest {
    /// Shown in settings.
    pub name: String,
    /// BCP 47 tag, for example `en-GB`.
    pub language: String,
    /// Who made the voice.
    pub author: String,
    /// License of the recordings, preferably an SPDX identifier.
    pub license: String,
    /// Version of the pack.
    pub version: String,
    /// Optional: `male`, `female`, or anything else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
    /// Optional: a short description for settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional: where the voice came from, for generated packs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PackSource>,
}

/// Where a generated pack's voice came from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackSource {
    /// The synthesiser voice, for example `en_GB-cori-medium`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// Where the voice was downloaded from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The dataset or model card that states the license.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_url: Option<String>,
    /// The tool that generated the recordings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<String>,
}

impl PackManifest {
    /// Parses `pack.toml`. Required fields must be present and not blank.
    pub fn parse(text: &str) -> Result<PackManifest, String> {
        let manifest: PackManifest = toml::from_str(text).map_err(|e| e.to_string())?;
        for (field, value) in [
            ("name", &manifest.name),
            ("language", &manifest.language),
            ("author", &manifest.author),
            ("license", &manifest.license),
            ("version", &manifest.version),
        ] {
            if value.trim().is_empty() {
                return Err(format!("`{field}` is empty"));
            }
        }
        Ok(manifest)
    }

    /// Serialises to `pack.toml` text.
    pub fn to_toml(&self) -> String {
        toml::to_string(self).expect("a manifest always serialises")
    }
}

/// A pack found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackInfo {
    /// The folder name.
    pub id: String,
    pub dir: PathBuf,
    pub manifest: PackManifest,
    /// Files of [`Phrase::all`] the pack does not contain (relative paths).
    /// The default pack, or text, stands in for them.
    pub missing: Vec<String>,
}

impl PackInfo {
    /// Reads and validates the pack in `dir`.
    pub fn load(dir: &Path) -> Result<PackInfo, String> {
        let id = dir
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("the folder name is not valid UTF-8")?
            .to_string();
        let text = fs::read_to_string(dir.join(MANIFEST))
            .map_err(|e| format!("cannot read {MANIFEST}: {e}"))?;
        let manifest = PackManifest::parse(&text).map_err(|e| format!("{MANIFEST}: {e}"))?;
        let missing = missing_files(dir);
        Ok(PackInfo {
            id,
            dir: dir.to_path_buf(),
            manifest,
            missing,
        })
    }

    /// True if the pack has every phrase.
    pub fn is_complete(&self) -> bool {
        self.missing.is_empty()
    }

    /// The first file of `phrase` this pack has.
    pub fn file_for(&self, phrase: Phrase) -> Option<PathBuf> {
        phrase
            .candidates()
            .into_iter()
            .map(|rel| self.dir.join(rel))
            .find(|path| path.is_file())
    }
}

/// Every phrase file `dir` lacks. A phrase with a fallback inside the pack
/// (the 180 call) counts as present if any of its files is.
pub fn missing_files(dir: &Path) -> Vec<String> {
    Phrase::all()
        .into_iter()
        .filter(|p| !p.candidates().iter().any(|rel| dir.join(rel).is_file()))
        .filter_map(Phrase::file)
        .collect()
}

/// A folder that looked like a pack but could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackProblem {
    pub dir: PathBuf,
    pub message: String,
}

/// The result of scanning for packs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Discovery {
    /// Usable packs, sorted by name. When two folders share an id, the one
    /// in the earlier search directory wins.
    pub packs: Vec<PackInfo>,
    /// Folders with a `pack.toml` that could not be read.
    pub problems: Vec<PackProblem>,
}

/// The user data directory: `$XDG_DATA_HOME`, else `~/.local/share`
/// (`%APPDATA%` on Windows).
pub fn data_dir() -> Option<PathBuf> {
    let non_empty = |key: &str| std::env::var_os(key).filter(|v| !v.is_empty());
    if let Some(dir) = non_empty("XDG_DATA_HOME") {
        return Some(PathBuf::from(dir));
    }
    if cfg!(windows)
        && let Some(dir) = non_empty("APPDATA")
    {
        return Some(PathBuf::from(dir));
    }
    non_empty("HOME").map(|home| PathBuf::from(home).join(".local/share"))
}

/// `<data dir>/rusty-darts/voices`, where packs are installed.
pub fn user_voices_dir() -> Option<PathBuf> {
    data_dir().map(|d| d.join(APP_DIR).join("voices"))
}

/// The user voices folder followed by `extra` folders.
pub fn search_dirs(extra: &[PathBuf]) -> Vec<PathBuf> {
    user_voices_dir()
        .into_iter()
        .chain(extra.iter().cloned())
        .collect()
}

/// Scans each folder in `dirs` for pack folders (sub-folders with a
/// `pack.toml`). Missing folders are skipped silently.
pub fn discover(dirs: &[PathBuf]) -> Discovery {
    let mut found = Discovery::default();
    let mut seen = HashSet::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut subdirs: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.join(MANIFEST).is_file())
            .collect();
        subdirs.sort();
        for sub in subdirs {
            match PackInfo::load(&sub) {
                Ok(pack) => {
                    if seen.insert(pack.id.clone()) {
                        found.packs.push(pack);
                    }
                }
                Err(message) => found.problems.push(PackProblem { dir: sub, message }),
            }
        }
    }
    found
        .packs
        .sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name).then(a.id.cmp(&b.id)));
    found
}

/// What to play for a phrase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// A recording.
    File(PathBuf),
    /// No recording anywhere: show this text and carry on.
    Text(String),
}

/// The installed packs, and the fallback chain between them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Library {
    packs: Vec<PackInfo>,
}

impl Library {
    pub fn new(packs: Vec<PackInfo>) -> Library {
        Library { packs }
    }

    /// Discovers packs in the user voices folder and `extra` folders.
    pub fn discover(extra: &[PathBuf]) -> (Library, Vec<PackProblem>) {
        let found = discover(&search_dirs(extra));
        (Library::new(found.packs), found.problems)
    }

    pub fn packs(&self) -> &[PackInfo] {
        &self.packs
    }

    pub fn get(&self, id: &str) -> Option<&PackInfo> {
        self.packs.iter().find(|p| p.id == id)
    }

    /// The chosen pack's recording, else the default pack's, else the text.
    pub fn resolve(&self, pack_id: &str, phrase: Phrase) -> Resolved {
        let chain = [
            Some(pack_id),
            (pack_id != DEFAULT_PACK_ID).then_some(DEFAULT_PACK_ID),
        ];
        chain
            .into_iter()
            .flatten()
            .filter_map(|id| self.get(id))
            .find_map(|pack| pack.file_for(phrase))
            .map_or_else(|| Resolved::Text(phrase.display_text()), Resolved::File)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A fresh, empty temporary folder, removed on drop.
    pub(crate) struct TempDir(pub PathBuf);

    impl TempDir {
        pub(crate) fn new(tag: &str) -> TempDir {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "darts-caller-{tag}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub(crate) const MANIFEST_TEXT: &str = r#"
name = "Test Voice"
language = "en-GB"
author = "Someone"
license = "CC0-1.0"
version = "1.0.0"
"#;

    /// Writes a pack with `files` (relative paths) holding dummy bytes.
    pub(crate) fn write_pack(root: &Path, id: &str, name: &str, files: &[&str]) -> PathBuf {
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(MANIFEST),
            MANIFEST_TEXT.replace("Test Voice", name),
        )
        .unwrap();
        for rel in files {
            let path = dir.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"RIFF").unwrap();
        }
        dir
    }

    fn all_files() -> Vec<String> {
        Phrase::all().into_iter().filter_map(Phrase::file).collect()
    }

    #[test]
    fn parses_a_minimal_manifest() {
        let m = PackManifest::parse(MANIFEST_TEXT).unwrap();
        assert_eq!(m.name, "Test Voice");
        assert_eq!(m.language, "en-GB");
        assert_eq!(m.license, "CC0-1.0");
        assert_eq!(m.gender, None);
        assert_eq!(m.source, None);
    }

    #[test]
    fn parses_optional_fields_and_round_trips() {
        let text = format!(
            "{MANIFEST_TEXT}gender = \"female\"\ndescription = \"Calm\"\n\n[source]\nvoice = \"en_GB-cori-medium\"\nurl = \"https://example.org/v.onnx\"\n"
        );
        let m = PackManifest::parse(&text).unwrap();
        assert_eq!(m.gender.as_deref(), Some("female"));
        assert_eq!(
            m.source.as_ref().unwrap().voice.as_deref(),
            Some("en_GB-cori-medium")
        );
        assert_eq!(PackManifest::parse(&m.to_toml()).unwrap(), m);
    }

    #[test]
    fn rejects_missing_blank_or_unknown_fields() {
        assert!(PackManifest::parse("name = \"x\"").is_err());
        let blank = MANIFEST_TEXT.replace("Someone", " ");
        assert!(PackManifest::parse(&blank).unwrap_err().contains("author"));
        let unknown = format!("{MANIFEST_TEXT}colour = \"red\"\n");
        assert!(PackManifest::parse(&unknown).is_err());
        assert!(PackManifest::parse("not toml at all [").is_err());
    }

    #[test]
    fn reports_missing_files() {
        let tmp = TempDir::new("missing");
        let files = all_files();
        let mut present: Vec<&str> = files.iter().map(String::as_str).collect();
        present.retain(|f| *f != "score/60.wav" && *f != "event/bust.wav");
        let dir = write_pack(&tmp.0, "p", "P", &present);
        let pack = PackInfo::load(&dir).unwrap();
        assert_eq!(pack.missing, ["score/60.wav", "event/bust.wav"]);
        assert!(!pack.is_complete());

        let full: Vec<&str> = files.iter().map(String::as_str).collect();
        let dir = write_pack(&tmp.0, "q", "Q", &full);
        assert!(PackInfo::load(&dir).unwrap().is_complete());
    }

    #[test]
    fn ton_eighty_is_present_if_the_plain_180_is() {
        let tmp = TempDir::new("ton80");
        let dir = write_pack(&tmp.0, "p", "P", &["score/180.wav"]);
        let pack = PackInfo::load(&dir).unwrap();
        assert!(!pack.missing.contains(&"event/ton_eighty.wav".to_string()));
        assert_eq!(
            pack.file_for(Phrase::TonEighty),
            Some(dir.join("score/180.wav"))
        );
    }

    #[test]
    fn discovers_packs_without_recompiling() {
        let user = TempDir::new("user");
        let extra = TempDir::new("extra");
        write_pack(&user.0, "b-pack", "Bravo", &[]);
        write_pack(&user.0, "a-pack", "Alpha", &[]);
        // Same id in a later folder: the earlier one wins.
        write_pack(&extra.0, "a-pack", "Shadowed", &[]);
        write_pack(&extra.0, "c-pack", "Charlie", &[]);
        // Not a pack: no manifest.
        fs::create_dir_all(extra.0.join("junk")).unwrap();
        // A broken manifest is reported, not fatal.
        let broken = extra.0.join("broken");
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join(MANIFEST), "name = 3").unwrap();

        let found = discover(&[
            user.0.clone(),
            PathBuf::from("/nonexistent/darts"),
            extra.0.clone(),
        ]);
        let names: Vec<&str> = found
            .packs
            .iter()
            .map(|p| p.manifest.name.as_str())
            .collect();
        assert_eq!(names, ["Alpha", "Bravo", "Charlie"]);
        assert_eq!(found.packs[0].id, "a-pack");
        assert_eq!(found.problems.len(), 1);
        assert_eq!(found.problems[0].dir, broken);

        // A pack added later shows up on the next scan.
        write_pack(&extra.0, "d-pack", "Delta", &[]);
        assert_eq!(discover(&[user.0.clone(), extra.0.clone()]).packs.len(), 4);
    }

    #[test]
    fn fallback_chain_pack_then_default_then_text() {
        let tmp = TempDir::new("chain");
        write_pack(
            &tmp.0,
            DEFAULT_PACK_ID,
            "Default",
            &["score/60.wav", "score/100.wav", "event/ton_eighty.wav"],
        );
        write_pack(&tmp.0, "mine", "Mine", &["score/60.wav", "score/180.wav"]);
        let lib = Library::new(discover(std::slice::from_ref(&tmp.0)).packs);
        let mine = tmp.0.join("mine");
        let default = tmp.0.join(DEFAULT_PACK_ID);

        assert_eq!(
            lib.resolve("mine", Phrase::Score(60)),
            Resolved::File(mine.join("score/60.wav"))
        );
        assert_eq!(
            lib.resolve("mine", Phrase::Score(100)),
            Resolved::File(default.join("score/100.wav"))
        );
        assert_eq!(
            lib.resolve("mine", Phrase::Score(140)),
            Resolved::Text("140".into())
        );
        // The chosen pack's own 180 beats the default pack's celebratory call.
        assert_eq!(
            lib.resolve("mine", Phrase::TonEighty),
            Resolved::File(mine.join("score/180.wav"))
        );
        // An unknown pack id falls back to the default pack.
        assert_eq!(
            lib.resolve("gone", Phrase::Score(60)),
            Resolved::File(default.join("score/60.wav"))
        );
        // Values outside the pack's range are always text.
        assert_eq!(
            lib.resolve("mine", Phrase::Remaining(301)),
            Resolved::Text("You require 301".into())
        );
        // No packs at all: text.
        assert_eq!(
            Library::default().resolve(DEFAULT_PACK_ID, Phrase::Bust),
            Resolved::Text("Bust".into())
        );
    }
}
