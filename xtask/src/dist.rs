//! `cargo xtask dist`: assembles a portable release folder, and on Linux a
//! `.tar.gz` of it. The Windows installer (packaging/windows) is built from
//! the same folder.
//!
//! ```text
//! dist/rusty-darts-<version>-<os>-x86_64/
//!   rusty-darts(.exe)
//!   README.txt  LICENSE.md  LICENSE-MIT  LICENSE-APACHE  THIRD_PARTY.md
//!   licenses/              OFL, Apache-2.0 (Vosk), voice attribution,
//!                          MinGW runtime licences (Windows)
//!   resources/models/      vosk-model-small-en-us-0.15
//!   resources/voices/      en-gb-cori, en-gb-northern-male
//!   resources/vosk/        libvosk.so, or libvosk.dll + MinGW DLLs
//!   resources/RELEASE      "rusty-darts <version> <os>-x86_64": marks a
//!                          release, so the updater may replace it
//!   rusty-darts.desktop, rusty-darts.svg, install-desktop-entry.sh (Linux)
//! ```
//!
//! The layout under `resources/` is the one `darts-paths` searches.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};

use crate::fetch::{self, MODEL_SMALL};
use crate::piper::VOICES;

#[derive(Debug, clap::Args)]
pub struct DistArgs {
    /// Output folder.
    #[arg(long, default_value = "dist")]
    pub out: PathBuf,
    /// Where `fetch-models` unpacked the Vosk library and the small model.
    #[arg(long, default_value = "models")]
    pub models: PathBuf,
    /// Folder holding the voice pack folders (default: the user voices
    /// folder, where `voice-pack --shipped` installs them).
    #[arg(long)]
    pub voices: Option<PathBuf>,
    /// Use this binary instead of building `target/release/rusty-darts`.
    #[arg(long)]
    pub binary: Option<PathBuf>,
    /// Also pack the folder into a .tar.gz (Linux).
    #[arg(long)]
    pub archive: bool,
}

/// `<os>` in the folder name.
fn os_name() -> &'static str {
    if cfg!(windows) { "windows" } else { "linux" }
}

/// The release folder name, e.g. `rusty-darts-0.1.0-linux-x86_64`.
pub fn folder_name(version: &str, os: &str) -> String {
    format!("rusty-darts-{version}-{os}-x86_64")
}

/// The content of `resources/RELEASE`; must match what darts-update expects.
pub fn release_marker(version: &str, os: &str) -> String {
    format!("rusty-darts {version} {os}-x86_64")
}

pub fn run(args: &DistArgs) -> anyhow::Result<()> {
    let root = workspace_root();
    let version = env!("CARGO_PKG_VERSION");
    let exe_name = format!("rusty-darts{}", std::env::consts::EXE_SUFFIX);

    let binary = match &args.binary {
        Some(b) => b.clone(),
        None => {
            build_release(&root)?;
            root.join("target/release").join(&exe_name)
        }
    };
    if !binary.is_file() {
        bail!("{} not found", binary.display());
    }

    let lib = fetch::libvosk();
    for asset in [lib, MODEL_SMALL] {
        if !fetch::is_installed(asset, &args.models) {
            bail!(
                "{} is missing or unverified in {}; run `cargo xtask fetch-models`",
                asset.folder,
                args.models.display()
            );
        }
    }
    let voices = match &args.voices {
        Some(v) => v.clone(),
        None => darts_caller::pack::user_voices_dir()
            .context("cannot find the user voices folder; pass --voices")?,
    };

    let name = folder_name(version, os_name());
    let out = args.out.join(&name);
    if out.exists() {
        fs::remove_dir_all(&out).with_context(|| format!("removing {}", out.display()))?;
    }
    let resources = out.join(darts_paths::RESOURCES_DIR);
    fs::create_dir_all(&resources)?;

    println!("Assembling {}", out.display());
    copy_file(&binary, &out.join(&exe_name))?;
    // Without this marker the app treats itself as a development build and
    // never replaces its own files (darts-update).
    fs::write(
        resources.join(darts_update::install::RELEASE_MARKER),
        format!("{}\n", release_marker(version, os_name())),
    )?;

    // Speech model.
    copy_dir(
        &args.models.join(MODEL_SMALL.folder),
        &resources.join("models").join(MODEL_SMALL.folder),
    )?;

    // Vosk library: the shared libraries only (no .lib, no header).
    let vosk_out = resources.join("vosk");
    fs::create_dir_all(&vosk_out)?;
    let mut libs = 0;
    for entry in fs::read_dir(args.models.join(lib.folder))? {
        let path = entry?.path();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if matches!(ext, "so" | "dll" | "dylib") {
            copy_file(&path, &vosk_out.join(path.file_name().unwrap_or_default()))?;
            libs += 1;
        }
    }
    if cfg!(windows) && libs < 4 {
        bail!("expected libvosk.dll and three MinGW DLLs, found {libs} libraries");
    }

    // Voice packs: complete, or refuse.
    for voice in VOICES {
        let dir = voices.join(voice.pack_id);
        let pack = darts_caller::PackInfo::load(&dir)
            .map_err(|e| anyhow::anyhow!("voice pack {}: {e}", dir.display()))?;
        if !pack.is_complete() {
            bail!(
                "voice pack {} lacks {} files (first: {}); regenerate it with `cargo xtask voice-pack --shipped`",
                dir.display(),
                pack.missing.len(),
                pack.missing[0]
            );
        }
        copy_dir(&dir, &resources.join("voices").join(voice.pack_id))?;
    }

    // Licences and documentation.
    for f in [
        "LICENSE.md",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "THIRD_PARTY.md",
    ] {
        copy_file(&root.join(f), &out.join(f))?;
    }
    copy_file(&root.join("packaging/README.txt"), &out.join("README.txt"))?;
    let licenses = out.join("licenses");
    fs::create_dir_all(&licenses)?;
    copy_file(
        &root.join("crates/app/fonts/OFL.txt"),
        &licenses.join("OFL-1.1-Sofia-Sans.txt"),
    )?;
    copy_file(
        &root.join("LICENSE-APACHE"),
        &licenses.join("Apache-2.0-Vosk.txt"),
    )?;
    copy_file(
        &root.join("packaging/licenses/VOICES.txt"),
        &licenses.join("VOICES.txt"),
    )?;
    copy_file(
        &root.join("packaging/licenses/Skia-BSD-3-Clause.txt"),
        &licenses.join("Skia-BSD-3-Clause.txt"),
    )?;
    let crates = crate_licences(&root).context("collecting the Rust crate licences")?;
    fs::write(licenses.join("RUST-CRATES.txt"), crates)?;
    if cfg!(windows) {
        for f in [
            "MINGW-RUNTIME.txt",
            "GPL-3.0.txt",
            "GCC-RUNTIME-LIBRARY-EXCEPTION-3.1.txt",
            "winpthreads-COPYING.txt",
        ] {
            copy_file(&root.join("packaging/licenses").join(f), &licenses.join(f))?;
        }
    } else {
        copy_file(
            &root.join("packaging/linux/rusty-darts.desktop"),
            &out.join("rusty-darts.desktop"),
        )?;
        copy_file(
            &root.join("assets/rusty-darts.svg"),
            &out.join("rusty-darts.svg"),
        )?;
        copy_file(
            &root.join("packaging/linux/install-desktop-entry.sh"),
            &out.join("install-desktop-entry.sh"),
        )?;
    }

    println!("✓ {}", out.display());
    if args.archive {
        let archive = args.out.join(format!("{name}.tar.gz"));
        let status = Command::new("tar")
            .arg("-C")
            .arg(&args.out)
            .arg("-czf")
            .arg(&archive)
            .arg(&name)
            .status()
            .context("running tar")?;
        if !status.success() {
            bail!("tar failed");
        }
        println!("✓ {}", archive.display());
    }
    Ok(())
}

/// The licence texts of every crate compiled into the app (normal
/// dependencies of darts-app for this platform, not build or dev tools),
/// each distinct text once with the crates that carry it. Many licences
/// (MIT, BSD) require their notice to accompany binary distributions.
fn crate_licences(root: &Path) -> anyhow::Result<String> {
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    let triple = if cfg!(windows) {
        "x86_64-pc-windows-msvc"
    } else {
        "x86_64-unknown-linux-gnu"
    };
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .current_dir(root)
        .args(["metadata", "--format-version", "1", "--locked"])
        .args(["--filter-platform", triple])
        .output()
        .context("running cargo metadata")?;
    if !output.status.success() {
        bail!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let meta: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let packages: HashMap<&str, &serde_json::Value> = meta["packages"]
        .as_array()
        .context("no packages")?
        .iter()
        .filter_map(|p| Some((p["id"].as_str()?, p)))
        .collect();
    let members: BTreeSet<&str> = meta["workspace_members"]
        .as_array()
        .context("no workspace members")?
        .iter()
        .filter_map(|m| m.as_str())
        .collect();
    let nodes: HashMap<&str, &serde_json::Value> = meta["resolve"]["nodes"]
        .as_array()
        .context("no resolve graph")?
        .iter()
        .filter_map(|n| Some((n["id"].as_str()?, n)))
        .collect();
    let app = packages
        .values()
        .find(|p| p["name"] == "darts-app")
        .and_then(|p| p["id"].as_str())
        .context("darts-app not found")?;

    // Walk normal dependencies from the app.
    let mut seen = BTreeSet::new();
    let mut stack = vec![app];
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(node) = nodes.get(id) else { continue };
        for dep in node["deps"].as_array().into_iter().flatten() {
            let normal = dep["dep_kinds"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|k| k["kind"].is_null());
            if normal && let Some(pkg) = dep["pkg"].as_str() {
                stack.push(pkg);
            }
        }
    }

    // Group crates by licence text.
    let mut by_text: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut without_file: BTreeSet<String> = BTreeSet::new();
    for id in seen.iter().filter(|id| !members.contains(*id)) {
        let Some(pkg) = packages.get(id) else {
            continue;
        };
        let label = format!(
            "{} {} ({})",
            pkg["name"].as_str().unwrap_or("?"),
            pkg["version"].as_str().unwrap_or("?"),
            pkg["license"].as_str().unwrap_or("no licence field")
        );
        let dir = Path::new(pkg["manifest_path"].as_str().unwrap_or(""))
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let texts = licence_files(&dir);
        if texts.is_empty() {
            without_file.insert(label.clone());
        }
        for text in texts {
            by_text.entry(text).or_default().insert(label.clone());
        }
    }

    let mut out = String::from(
        "Rust crates compiled into Rusty Darts\n\
         =====================================\n\n\
         Generated by `cargo xtask dist` from Cargo.lock. Each licence text\n\
         appears once, after the crates it comes with.\n\n",
    );
    let mut groups: Vec<_> = by_text.into_iter().collect();
    groups.sort_by(|a, b| a.1.iter().next().cmp(&b.1.iter().next()));
    for (text, crates) in groups {
        out.push_str(&"-".repeat(72));
        out.push('\n');
        for c in &crates {
            out.push_str(c);
            out.push('\n');
        }
        out.push('\n');
        out.push_str(text.trim_end());
        out.push_str("\n\n");
    }
    if !without_file.is_empty() {
        out.push_str(&"-".repeat(72));
        out.push_str(
            "\nCrates without a licence file in their package; their licence is\n\
             the SPDX expression shown (texts: LICENSE-MIT, LICENSE-APACHE and\n\
             the files above):\n\n",
        );
        for c in &without_file {
            out.push_str(c);
            out.push('\n');
        }
    }
    Ok(out)
}

/// The licence files at the root of a crate package (and in `LICENSES/`).
fn licence_files(dir: &Path) -> Vec<String> {
    let is_licence = |name: &str| {
        let n = name.to_ascii_uppercase();
        ["LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT"]
            .iter()
            .any(|p| n.starts_with(p))
    };
    let mut paths: Vec<PathBuf> = Vec::new();
    for d in [dir.to_path_buf(), dir.join("LICENSES")] {
        let Ok(entries) = fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let in_licenses_dir = d.ends_with("LICENSES");
            if e.path().is_file() && (in_licenses_dir || is_licence(&name)) {
                paths.push(e.path());
            }
        }
    }
    paths.sort();
    paths
        .iter()
        .filter_map(|p| fs::read_to_string(p).ok())
        .collect()
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn build_release(root: &Path) -> anyhow::Result<()> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    println!("Building the release binary");
    let status = Command::new(cargo)
        .current_dir(root)
        .args(["build", "--release", "--locked", "-p", "darts-app"])
        .status()
        .context("running cargo build")?;
    if !status.success() {
        bail!("cargo build failed");
    }
    Ok(())
}

fn copy_file(from: &Path, to: &Path) -> anyhow::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(from, to)
        .with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
    Ok(())
}

/// Copies a folder tree. Symlinks are refused: a release must be
/// self-contained.
pub fn copy_dir(from: &Path, to: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
    let mut entries: Vec<_> = fs::read_dir(from)
        .with_context(|| format!("listing {}", from.display()))?
        .collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let kind = entry.file_type()?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if kind.is_symlink() {
            bail!("{} is a symlink", src.display());
        } else if kind.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            copy_file(&src, &dst)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(
            folder_name("0.1.0", "linux"),
            "rusty-darts-0.1.0-linux-x86_64"
        );
    }

    #[test]
    fn release_marker_matches_the_updater() {
        let v = darts_update::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        for (os, platform) in [
            ("linux", darts_update::Platform::LinuxX64),
            ("windows", darts_update::Platform::WindowsX64),
        ] {
            assert_eq!(
                release_marker(env!("CARGO_PKG_VERSION"), os),
                darts_update::install::marker_line(&v, platform)
            );
            // The archive and installer names the updater looks for.
            let name = darts_update::release::asset_name(&v, platform);
            assert!(name.starts_with(&folder_name(env!("CARGO_PKG_VERSION"), os)));
        }
    }

    #[test]
    fn copies_a_tree() {
        let base = std::env::temp_dir().join(format!("xtask-dist-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("a/b")).unwrap();
        fs::write(base.join("a/top.txt"), b"1").unwrap();
        fs::write(base.join("a/b/deep.txt"), b"2").unwrap();
        copy_dir(&base.join("a"), &base.join("c")).unwrap();
        assert_eq!(fs::read(base.join("c/b/deep.txt")).unwrap(), b"2");
        assert_eq!(fs::read(base.join("c/top.txt")).unwrap(), b"1");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn packaging_files_exist() {
        let root = workspace_root();
        for f in [
            "LICENSE.md",
            "LICENSE-MIT",
            "LICENSE-APACHE",
            "THIRD_PARTY.md",
            "packaging/README.txt",
            "packaging/licenses/VOICES.txt",
            "packaging/licenses/Skia-BSD-3-Clause.txt",
            "packaging/licenses/MINGW-RUNTIME.txt",
            "packaging/licenses/GPL-3.0.txt",
            "packaging/licenses/GCC-RUNTIME-LIBRARY-EXCEPTION-3.1.txt",
            "packaging/licenses/winpthreads-COPYING.txt",
            "packaging/linux/rusty-darts.desktop",
            "packaging/linux/install-desktop-entry.sh",
            "packaging/windows/rusty-darts.iss",
            "packaging/windows/rusty-darts.ico",
            "crates/app/fonts/OFL.txt",
            "assets/rusty-darts.svg",
        ] {
            assert!(root.join(f).is_file(), "{f} is missing");
        }
    }
}
