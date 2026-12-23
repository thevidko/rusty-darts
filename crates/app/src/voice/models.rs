//! Speech models: where they are found and how each one measured.
//!
//! Models are folders. They are searched in this order, and the first
//! folder with a given name wins:
//!
//! 1. `RUSTY_DARTS_MODELS` (one or more paths, separated like `PATH`),
//! 2. `$XDG_DATA_HOME/rusty-darts/models` (next to the database),
//! 3. `./models` (development checkouts).
//!
//! The Vosk library (`libvosk.so`, `vosk.dll`, `libvosk.dylib`) is looked
//! for in the same places, directly or one folder down.

use std::path::{Path, PathBuf};

use darts_voice::decision::Thresholds;
use darts_voice::vosk::Endpoint;

/// The model used when the user has not chosen one and it is installed.
pub const DEFAULT_MODEL: &str = "vosk-model-small-en-us-0.15";

/// One model's results on the user's recordings from the oche, measured
/// with `xtask eval`, and the thresholds that evaluation recommended.
/// Rates are for visit totals, the thing that matters most in play.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measured {
    /// The model's folder name.
    pub id: &'static str,
    /// Totals recorded correctly without asking or after one question.
    pub correct: f32,
    /// Totals recorded as a different number.
    pub wrong: f32,
    /// Totals the app asked about ("Sixty?").
    pub asked: f32,
    /// 95th percentile, end of speech to result, in seconds.
    pub p95_s: f32,
    pub thresholds: Thresholds,
    pub endpoint: Endpoint,
    /// Where the numbers come from.
    pub source: &'static str,
}

/// Every measured model. Values are copied from the reports named in
/// `source` (199/200 utterances recorded by the user at the oche, quiet,
/// with music and with conversation). A model not listed here shows "not
/// measured" and uses [`unmeasured_thresholds`].
pub const MEASURED: &[Measured] = &[
    Measured {
        id: "vosk-model-small-en-us-0.15",
        correct: 0.883,
        wrong: 0.016,
        asked: 0.078,
        p95_s: 0.90,
        thresholds: Thresholds {
            accept: 0.85,
            accept_high_risk: 0.85,
            confirm: 0.48,
        },
        endpoint: Endpoint {
            rule2: 0.3,
            rule3: 0.5,
            rule4: 0.7,
        },
        source: "reports/oche-1d.txt, totals",
    },
    Measured {
        id: "vosk-model-en-us-0.22-lgraph",
        correct: 0.900,
        wrong: 0.0,
        asked: 0.331,
        p95_s: 1.20,
        thresholds: Thresholds {
            accept: 0.73,
            accept_high_risk: 0.99,
            confirm: 0.50,
        },
        endpoint: Endpoint {
            rule2: 0.3,
            rule3: 0.5,
            rule4: 0.7,
        },
        source: "reports/oche-1c.txt, totals",
    },
];

/// The measurements for model `id`, if it was measured.
pub fn measured(id: &str) -> Option<&'static Measured> {
    MEASURED.iter().find(|m| m.id == id)
}

/// Thresholds for a model nobody measured: cautious, so it asks more
/// rather than records wrongly.
pub fn unmeasured_thresholds() -> Thresholds {
    Thresholds::default()
}

/// Thresholds and endpoint rules to run model `id` with.
pub fn tuning(id: &str) -> (Thresholds, Option<Endpoint>) {
    match measured(id) {
        Some(m) => (m.thresholds, Some(m.endpoint)),
        None => (unmeasured_thresholds(), None),
    }
}

/// A model folder found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundModel {
    /// The folder name, e.g. "vosk-model-small-en-us-0.15".
    pub id: String,
    pub dir: PathBuf,
}

/// The folders searched for models and the library, in order.
pub fn search_roots() -> Vec<PathBuf> {
    roots_from(
        std::env::var_os("RUSTY_DARTS_MODELS"),
        darts_storage::default_path()
            .parent()
            .map(Path::to_path_buf),
    )
}

fn roots_from(env: Option<std::ffi::OsString>, app_data: Option<PathBuf>) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = env
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    if let Some(d) = app_data {
        roots.push(d.join("models"));
    }
    roots.push(PathBuf::from("models"));
    roots.retain(|r| !r.as_os_str().is_empty());
    roots
}

/// True for a Vosk model that can be restricted to a phrase list at run
/// time (a lookahead graph). Models with a precompiled graph cannot, and
/// are not offered: the app depends on the restricted grammar.
fn is_grammar_model(dir: &Path) -> bool {
    dir.join("am").is_dir()
        && dir.join("conf").is_dir()
        && dir.join("graph").join("HCLr.fst").is_file()
        && dir.join("graph").join("Gr.fst").is_file()
}

/// Every usable model under `roots`, the first folder of a name winning,
/// sorted by name.
pub fn find_models(roots: &[PathBuf]) -> Vec<FoundModel> {
    let mut found: Vec<FoundModel> = Vec::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut here: Vec<FoundModel> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| is_grammar_model(p))
            .filter_map(|dir| {
                let id = dir.file_name()?.to_string_lossy().into_owned();
                Some(FoundModel { id, dir })
            })
            .collect();
        here.sort_by(|a, b| a.id.cmp(&b.id));
        for m in here {
            if !found.iter().any(|f| f.id == m.id) {
                found.push(m);
            }
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found
}

/// The model to load: the chosen one if it is installed, else the
/// default, else the first found.
pub fn pick_model<'a>(found: &'a [FoundModel], chosen: Option<&str>) -> Option<&'a FoundModel> {
    chosen
        .and_then(|c| found.iter().find(|m| m.id == c))
        .or_else(|| found.iter().find(|m| m.id == DEFAULT_MODEL))
        .or_else(|| found.first())
}

/// The Vosk library under `roots`: directly in a root or one folder down
/// (as unpacked from the release zip).
pub fn find_library(roots: &[PathBuf]) -> Option<PathBuf> {
    let name = libloading::library_filename("vosk");
    for root in roots {
        let direct = root.join(&name);
        if direct.is_file() {
            return Some(direct);
        }
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();
        if let Some(lib) = dirs.iter().map(|d| d.join(&name)).find(|p| p.is_file()) {
            return Some(lib);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_model(root: &Path, id: &str, grammar: bool) {
        let dir = root.join(id);
        std::fs::create_dir_all(dir.join("am")).unwrap();
        std::fs::create_dir_all(dir.join("conf")).unwrap();
        std::fs::create_dir_all(dir.join("graph")).unwrap();
        if grammar {
            std::fs::write(dir.join("graph/HCLr.fst"), b"").unwrap();
            std::fs::write(dir.join("graph/Gr.fst"), b"").unwrap();
        } else {
            std::fs::write(dir.join("graph/HCLG.fst"), b"").unwrap();
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("rusty-darts-models-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn search_order() {
        let roots = roots_from(
            Some(std::env::join_paths(["/a", "/b"]).unwrap()),
            Some(PathBuf::from("/data/rusty-darts")),
        );
        assert_eq!(
            roots,
            [
                PathBuf::from("/a"),
                PathBuf::from("/b"),
                PathBuf::from("/data/rusty-darts/models"),
                PathBuf::from("models"),
            ]
        );
        assert_eq!(roots_from(None, None), [PathBuf::from("models")]);
    }

    #[test]
    fn finds_grammar_models_first_root_wins() {
        let a = scratch("a");
        let b = scratch("b");
        fake_model(&a, "vosk-model-en-us-0.22-lgraph", true);
        fake_model(&b, "vosk-model-en-us-0.22-lgraph", true);
        fake_model(&b, "vosk-model-small-en-us-0.15", true);
        fake_model(&b, "vosk-model-en-us-0.22", false);
        std::fs::create_dir_all(b.join("not-a-model")).unwrap();
        let found = find_models(&[a.clone(), b.clone(), a.join("missing")]);
        let ids: Vec<&str> = found.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "vosk-model-en-us-0.22-lgraph",
                "vosk-model-small-en-us-0.15"
            ]
        );
        assert!(found[0].dir.starts_with(&a));
        assert_eq!(pick_model(&found, None).unwrap().id, DEFAULT_MODEL);
        assert_eq!(
            pick_model(&found, Some("vosk-model-en-us-0.22-lgraph"))
                .unwrap()
                .id,
            "vosk-model-en-us-0.22-lgraph"
        );
        assert_eq!(
            pick_model(&found, Some("gone")).unwrap().id,
            DEFAULT_MODEL,
            "a removed choice falls back"
        );
        assert!(pick_model(&[], None).is_none());

        let lib_dir = b.join("vosk-linux-x86_64-0.3.45");
        std::fs::create_dir_all(&lib_dir).unwrap();
        assert_eq!(find_library(std::slice::from_ref(&a)), None);
        let lib = lib_dir.join(libloading::library_filename("vosk"));
        std::fs::write(&lib, b"").unwrap();
        assert_eq!(find_library(&[a.clone(), b.clone()]), Some(lib));
        let _ = std::fs::remove_dir_all(a);
        let _ = std::fs::remove_dir_all(b);
    }

    #[test]
    fn measured_table() {
        let small = measured(DEFAULT_MODEL).expect("the default model is measured");
        assert_eq!(small.thresholds.accept, 0.85);
        assert_eq!(small.thresholds.confirm, 0.48);
        let (t, e) = tuning("vosk-model-en-us-0.22-lgraph");
        assert_eq!(t.accept_high_risk, 0.99);
        assert!(e.is_some());
        let (t, e) = tuning("someone-elses-model");
        assert_eq!(t, Thresholds::default());
        assert!(e.is_none());
        for m in MEASURED {
            assert!(m.thresholds.confirm <= m.thresholds.accept, "{}", m.id);
            assert!(m.correct + m.wrong <= 1.0, "{}", m.id);
        }
    }
}
