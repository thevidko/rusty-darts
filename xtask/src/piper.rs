//! `cargo xtask fetch-piper`: installs Piper (a development tool for
//! generating caller voice packs) and the pinned English voices into
//! `models/piper/`.
//!
//! Piper is `piper-tts` (OHF-Voice/piper1-gpl, GPL-3.0-or-later) from PyPI,
//! installed into a private venv from `xtask/piper/requirements.txt`, where
//! every wheel is pinned by SHA-256. The older prebuilt binary
//! (rhasspy/piper 2023.11.14-2) cannot load the current voices: they need
//! Piper 1.5 or later. Voices come from rhasspy/piper-voices on Hugging
//! Face at a fixed revision, each file checked against its SHA-256.
//!
//! Sources and licenses are in THIRD_PARTY.md. Keep the two in step.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};

use crate::fetch::{download_verified, sha256_file};

/// The piper-voices revision every voice URL is pinned to.
pub const VOICES_REVISION: &str = "97f2183611472245675bc257b5849a85ad0e853e";
const VOICES_BASE: &str = "https://huggingface.co/rhasspy/piper-voices/resolve";

/// A Piper voice we ship a pack of, with everything pack.toml needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Voice {
    /// Piper's name, also the file stem: `en_GB-cori-medium`.
    pub name: &'static str,
    /// Folder in piper-voices: `en/en_GB/cori/medium`.
    pub repo_dir: &'static str,
    pub onnx_sha256: &'static str,
    pub json_sha256: &'static str,
    pub card_sha256: &'static str,
    /// The pack generated from it.
    pub pack_id: &'static str,
    pub pack_name: &'static str,
    pub language: &'static str,
    pub gender: &'static str,
    pub description: &'static str,
    /// The speaker and dataset, as the model card names them.
    pub author: &'static str,
    /// SPDX identifier, checked against the model card.
    pub license: &'static str,
    pub license_url: &'static str,
}

impl Voice {
    pub fn url(&self, file: &str) -> String {
        format!("{VOICES_BASE}/{VOICES_REVISION}/{}/{file}", self.repo_dir)
    }

    /// (file name, SHA-256) of every file to fetch.
    pub fn files(&self) -> [(String, &'static str); 3] {
        [
            (format!("{}.onnx", self.name), self.onnx_sha256),
            (format!("{}.onnx.json", self.name), self.json_sha256),
            ("MODEL_CARD".to_string(), self.card_sha256),
        ]
    }
}

/// British English, male.
pub const NORTHERN_ENGLISH_MALE: Voice = Voice {
    name: "en_GB-northern_english_male-medium",
    repo_dir: "en/en_GB/northern_english_male/medium",
    onnx_sha256: "41199d55776c142c151e018cf77bea80ca5f01b7b834f81cd781df5b751bf2fb",
    json_sha256: "0159d481609238e47e31114496d004b86d7b49d1f95a81adfb6e5ff758d99013",
    card_sha256: "a27eec63b7d43f040b0a691c15a3d9a2aeceab266768290efcb30584a6af832f",
    pack_id: "en-gb-northern-male",
    pack_name: "Northern English (male)",
    language: "en-GB",
    gender: "male",
    description: "British English, northern accent. Generated with Piper.",
    author: "Google crowdsourced UK and Ireland English dialect speech data (OpenSLR 83); Piper voice by the Piper project",
    license: "CC-BY-SA-4.0",
    license_url: "http://www.openslr.org/83/",
};

/// British English, female. The default pack.
pub const CORI: Voice = Voice {
    name: "en_GB-cori-medium",
    repo_dir: "en/en_GB/cori/medium",
    onnx_sha256: "2e0a55e140de672aa19b182602b407607bd2e6c35fc6020c0b1516053c02e995",
    json_sha256: "7204f5ead17759278419129290e51ebb414f09f7ac6cd0e567532592956bbbac",
    card_sha256: "b1cdf93d1b0586941518677eb69c4ebd2db65573c57daeb7e45d3a658aae6cb8",
    pack_id: darts_caller::DEFAULT_PACK_ID,
    pack_name: "Cori (female)",
    language: "en-GB",
    gender: "female",
    description: "British English, received pronunciation. Generated with Piper.",
    author: "Cori Samuel (LibriVox reader 92), Hi-Fi Multi-Speaker English TTS Dataset by NVIDIA (OpenSLR 109); Piper voice by the Piper project",
    license: "CC-BY-4.0",
    license_url: "https://www.openslr.org/109/",
};

/// Every voice `fetch-piper` installs and `voice-pack --shipped` builds.
pub const VOICES: [Voice; 2] = [NORTHERN_ENGLISH_MALE, CORI];

pub fn find_voice(name: &str) -> Option<Voice> {
    VOICES
        .into_iter()
        .find(|v| v.name == name || v.pack_id == name)
}

/// The pinned requirements, relative to the workspace root.
pub const REQUIREMENTS: &str = "xtask/piper/requirements.txt";
/// The synthesis driver, relative to the workspace root.
pub const SYNTH_SCRIPT: &str = "xtask/piper/synth.py";
const VENV_MARKER: &str = ".verified-requirements-sha256";

#[derive(Debug, clap::Args)]
pub struct FetchPiperArgs {
    /// Where to install.
    #[arg(long, default_value = "models/piper")]
    pub dir: PathBuf,
    /// The Python used to create the venv (3.12-3.14).
    #[arg(long, default_value = "python3")]
    pub python: String,
    /// Only fetch the voices.
    #[arg(long)]
    pub voices_only: bool,
}

/// Where things live under the install folder.
pub struct Layout {
    pub dir: PathBuf,
}

impl Layout {
    pub fn new(dir: &Path) -> Layout {
        Layout {
            dir: dir.to_path_buf(),
        }
    }
    pub fn venv(&self) -> PathBuf {
        self.dir.join("venv")
    }
    pub fn python(&self) -> PathBuf {
        if cfg!(windows) {
            self.venv().join("Scripts/python.exe")
        } else {
            self.venv().join("bin/python")
        }
    }
    pub fn voice_dir(&self, voice: &Voice) -> PathBuf {
        self.dir.join("voices").join(voice.name)
    }
    pub fn voice_model(&self, voice: &Voice) -> PathBuf {
        self.voice_dir(voice).join(format!("{}.onnx", voice.name))
    }
}

pub fn run(args: &FetchPiperArgs) -> anyhow::Result<()> {
    let layout = Layout::new(&args.dir);
    fs::create_dir_all(&layout.dir)
        .with_context(|| format!("creating {}", layout.dir.display()))?;
    if !args.voices_only {
        install_piper(&layout, &args.python)?;
    }
    for voice in VOICES {
        fetch_voice(&layout, &voice)?;
    }
    println!("Piper and voices are in {}", layout.dir.display());
    Ok(())
}

fn install_piper(layout: &Layout, python: &str) -> anyhow::Result<()> {
    let requirements = Path::new(REQUIREMENTS);
    let wanted = sha256_file(requirements)?;
    let marker = layout.venv().join(VENV_MARKER);
    if layout.python().is_file() && fs::read_to_string(&marker).is_ok_and(|s| s.trim() == wanted) {
        println!("✓ Piper already installed and verified");
        return Ok(());
    }
    if layout.venv().exists() {
        fs::remove_dir_all(layout.venv())?;
    }
    println!("Creating a Python venv in {}", layout.venv().display());
    run_cmd(
        Command::new(python)
            .args(["-I", "-m", "venv"])
            .arg(layout.venv()),
        "creating the venv (is python3 with the venv module installed?)",
    )?;
    println!("Installing Piper (hash-checked wheels from {REQUIREMENTS})");
    run_cmd(
        Command::new(layout.python())
            .args([
                "-I",
                "-m",
                "pip",
                "install",
                "--disable-pip-version-check",
                "--no-input",
                "--require-hashes",
                "--no-deps",
                "--only-binary=:all:",
                "-r",
            ])
            .arg(requirements),
        "installing Piper",
    )?;
    run_cmd(
        Command::new(layout.python()).args(["-I", "-c", "import piper_tts; print('piper ok')"]),
        "checking the Piper install",
    )?;
    fs::write(marker, format!("{wanted}\n"))?;
    println!("✓ Piper installed");
    Ok(())
}

fn fetch_voice(layout: &Layout, voice: &Voice) -> anyhow::Result<()> {
    let dir = layout.voice_dir(voice);
    fs::create_dir_all(&dir)?;
    for (file, sha) in voice.files() {
        let path = dir.join(&file);
        if path.is_file() && sha256_file(&path)? == sha {
            continue;
        }
        let part = dir.join(format!("{file}.download"));
        download_verified(&voice.url(&file), sha, &part)?;
        fs::rename(&part, &path)?;
    }
    check_model_card(voice, &fs::read_to_string(dir.join("MODEL_CARD"))?)?;
    println!("✓ {} verified", voice.name);
    Ok(())
}

/// The `License:` line of a piper-voices MODEL_CARD.
pub fn model_card_license(card: &str) -> Option<String> {
    card.lines()
        .map(str::trim)
        .filter_map(|l| {
            l.strip_prefix("* License:")
                .or_else(|| l.strip_prefix("License:"))
        })
        .map(|l| l.trim().to_string())
        .next()
}

/// Refuses a voice whose model card no longer states the license we
/// recorded.
fn check_model_card(voice: &Voice, card: &str) -> anyhow::Result<()> {
    let Some(license) = model_card_license(card) else {
        bail!("{}: MODEL_CARD has no License line", voice.name);
    };
    let normal = |s: &str| {
        s.to_ascii_lowercase()
            .replace(['-', ' '], "")
            .replace("international", "")
    };
    let card_license = normal(&license);
    let expected = normal(voice.license);
    if !card_license.contains(&expected) {
        bail!(
            "{}: MODEL_CARD license is {license:?}, but {} was recorded",
            voice.name,
            voice.license
        );
    }
    Ok(())
}

pub fn run_cmd(cmd: &mut Command, what: &str) -> anyhow::Result<()> {
    let status = cmd
        .status()
        .with_context(|| format!("{what}: could not start {:?}", cmd.get_program()))?;
    if !status.success() {
        bail!("{what} failed ({status})");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_pinned_to_a_revision() {
        let url = CORI.url("MODEL_CARD");
        assert_eq!(
            url,
            format!(
                "https://huggingface.co/rhasspy/piper-voices/resolve/{VOICES_REVISION}/en/en_GB/cori/medium/MODEL_CARD"
            )
        );
        for v in VOICES {
            for (_, sha) in v.files() {
                assert_eq!(sha.len(), 64);
                assert!(sha.chars().all(|c| c.is_ascii_hexdigit()));
            }
        }
    }

    #[test]
    fn default_voice_is_british_and_in_the_list() {
        let v = find_voice(darts_caller::DEFAULT_PACK_ID).unwrap();
        assert_eq!(v.language, "en-GB");
        assert_eq!(find_voice("en_GB-cori-medium"), Some(CORI));
        assert_eq!(find_voice("nope"), None);
    }

    #[test]
    fn reads_and_checks_model_card_licenses() {
        let card = "# Model card\n\n## Dataset\n\n* URL: http://www.openslr.org/83/\n* License: CC-BY-SA 4.0 International\n";
        assert_eq!(
            model_card_license(card).as_deref(),
            Some("CC-BY-SA 4.0 International")
        );
        assert!(check_model_card(&NORTHERN_ENGLISH_MALE, card).is_ok());
        assert!(check_model_card(&CORI, card).is_err());
        let cori =
            "* License: CC BY 4.0 (Hi-Fi Multi-Speaker English TTS Dataset, NVIDIA Corporation)";
        assert!(check_model_card(&CORI, cori).is_ok());
        let nc = "* License: All rights reserved. **Not licensed for commercial use.**";
        assert!(check_model_card(&CORI, nc).is_err());
        assert!(check_model_card(&CORI, "no license here").is_err());
    }
}
