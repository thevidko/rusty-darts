//! `cargo xtask fetch-models`: downloads the Vosk library (the Linux or
//! the Windows build, matching the machine xtask runs on) and English
//! models, checks their SHA-256 and unpacks them into `models/`.
//!
//! Sources and licenses are recorded in THIRD_PARTY.md. Keep the two in
//! step when adding an asset.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail};
use sha2::{Digest, Sha256};

/// A downloadable zip whose single top-level folder is unpacked into the
/// models directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asset {
    pub url: &'static str,
    pub sha256: &'static str,
    /// Top-level folder inside the zip, and the folder created in `models/`.
    pub folder: &'static str,
    /// A file (relative to `folder`) that must exist after unpacking.
    pub check_file: &'static str,
}

impl Asset {
    pub fn file_name(&self) -> &'static str {
        self.url.rsplit('/').next().unwrap_or(self.url)
    }
}

pub const LIBVOSK: Asset = Asset {
    url: "https://github.com/alphacep/vosk-api/releases/download/v0.3.45/vosk-linux-x86_64-0.3.45.zip",
    sha256: "bbdc8ed85c43979f6443142889770ea95cbfbc56cffb5c5dcd73afa875c5fbb2",
    folder: "vosk-linux-x86_64-0.3.45",
    check_file: "libvosk.so",
};

/// The official Windows build: `libvosk.dll` plus the MinGW runtime DLLs it
/// needs (`libgcc_s_seh-1.dll`, `libstdc++-6.dll`, `libwinpthread-1.dll`).
pub const LIBVOSK_WINDOWS: Asset = Asset {
    url: "https://github.com/alphacep/vosk-api/releases/download/v0.3.45/vosk-win64-0.3.45.zip",
    sha256: "f1dcc9cca460630f81ea8f71794f69c80bed6556d2a4e6237b5785e1d2dff34b",
    folder: "vosk-win64-0.3.45",
    check_file: "libvosk.dll",
};

/// The Vosk library for the platform xtask runs on.
pub fn libvosk() -> Asset {
    if cfg!(windows) {
        LIBVOSK_WINDOWS
    } else {
        LIBVOSK
    }
}

pub const MODEL_SMALL: Asset = Asset {
    url: "https://alphacephei.com/vosk/models/vosk-model-small-en-us-0.15.zip",
    sha256: "30f26242c4eb449f948e42cb302dd7a686cb29a3423a8367f99ff41780942498",
    folder: "vosk-model-small-en-us-0.15",
    check_file: "am/final.mdl",
};

pub const MODEL_LGRAPH: Asset = Asset {
    url: "https://alphacephei.com/vosk/models/vosk-model-en-us-0.22-lgraph.zip",
    sha256: "d9838b4aaa82a75c4a17f5aca300eaca129aaab2a7cbf951bafbb500eb9c4334",
    folder: "vosk-model-en-us-0.22-lgraph",
    check_file: "am/final.mdl",
};

/// Marker written into an unpacked folder after its zip verified.
const MARKER: &str = ".verified-sha256";

#[derive(Debug, clap::Args)]
pub struct FetchArgs {
    /// Fetch the library and every model.
    #[arg(long, conflicts_with_all = ["small", "lgraph"])]
    pub all: bool,
    /// Fetch the library and the small English model (the default).
    #[arg(long)]
    pub small: bool,
    /// Fetch the library and the large English model with a dynamic graph.
    #[arg(long)]
    pub lgraph: bool,
    /// Where to unpack.
    #[arg(long, default_value = "models")]
    pub dir: PathBuf,
    /// Use zips already downloaded into this folder instead of the network.
    /// Their hashes are still checked.
    #[arg(long)]
    pub from: Option<PathBuf>,
}

impl FetchArgs {
    pub fn assets(&self) -> Vec<Asset> {
        let mut assets = vec![libvosk()];
        if self.all {
            assets.extend([MODEL_SMALL, MODEL_LGRAPH]);
        } else {
            if self.small || !self.lgraph {
                assets.push(MODEL_SMALL);
            }
            if self.lgraph {
                assets.push(MODEL_LGRAPH);
            }
        }
        assets
    }
}

pub fn run(args: &FetchArgs) -> anyhow::Result<()> {
    fs::create_dir_all(&args.dir).with_context(|| format!("creating {}", args.dir.display()))?;
    for asset in args.assets() {
        fetch(asset, &args.dir, args.from.as_deref())?;
    }
    println!("All assets are in {}", args.dir.display());
    Ok(())
}

/// True if `asset` is unpacked in `dir` and was verified against its hash.
pub fn is_installed(asset: Asset, dir: &Path) -> bool {
    let folder = dir.join(asset.folder);
    folder.join(asset.check_file).is_file()
        && fs::read_to_string(folder.join(MARKER)).is_ok_and(|s| s.trim() == asset.sha256)
}

fn fetch(asset: Asset, dir: &Path, from: Option<&Path>) -> anyhow::Result<()> {
    if is_installed(asset, dir) {
        println!("✓ {} already present and verified", asset.folder);
        return Ok(());
    }
    let (zip_path, downloaded) = match from {
        Some(from) => {
            let path = from.join(asset.file_name());
            if !path.is_file() {
                bail!("{} not found", path.display());
            }
            println!("Checking {}", path.display());
            let hash = sha256_file(&path)?;
            if hash != asset.sha256 {
                bail!(
                    "SHA-256 mismatch for {}: expected {}, got {hash}",
                    path.display(),
                    asset.sha256
                );
            }
            (path, false)
        }
        None => {
            let downloads = dir.join(".downloads");
            fs::create_dir_all(&downloads)?;
            let path = downloads.join(asset.file_name());
            download(asset, &path)?;
            (path, true)
        }
    };

    println!("Unpacking {}", asset.file_name());
    let staging = dir.join(format!(".unpack-{}", asset.folder));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(&staging)?;
    let file = fs::File::open(&zip_path)?;
    extract_zip(io::BufReader::new(file), &staging, asset.folder)
        .with_context(|| format!("unpacking {}", zip_path.display()))?;
    let unpacked = staging.join(asset.folder);
    if !unpacked.join(asset.check_file).is_file() {
        bail!(
            "{} does not contain {}/{}",
            zip_path.display(),
            asset.folder,
            asset.check_file
        );
    }
    fs::write(unpacked.join(MARKER), format!("{}\n", asset.sha256))?;
    let target = dir.join(asset.folder);
    if target.exists() {
        fs::remove_dir_all(&target)?;
    }
    fs::rename(&unpacked, &target)?;
    fs::remove_dir_all(&staging)?;
    if downloaded {
        fs::remove_file(&zip_path)?;
    }
    println!("✓ {} verified ({})", asset.folder, asset.sha256);
    Ok(())
}

fn download(asset: Asset, path: &Path) -> anyhow::Result<()> {
    download_verified(asset.url, asset.sha256, path)
}

/// Streams `url` to `path`, hashing on the way. A wrong hash deletes the
/// file.
pub fn download_verified(url: &str, sha256: &str, path: &Path) -> anyhow::Result<()> {
    println!("Downloading {url}");
    let response = ureq::get(url)
        .call()
        .with_context(|| format!("downloading {url}"))?;
    let body = response.into_body();
    let total = body.content_length();
    let mut reader = body.into_reader();
    let part = path.with_extension("part");
    let mut out = io::BufWriter::new(fs::File::create(&part)?);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut done: u64 = 0;
    let mut last_report = 0;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                drop(out);
                let _ = fs::remove_file(&part);
                return Err(e).context("download interrupted");
            }
        };
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        done += n as u64;
        if done - last_report >= 4 << 20 {
            last_report = done;
            match total {
                Some(t) => print!("\r  {} / {} MB", done >> 20, t >> 20),
                None => print!("\r  {} MB", done >> 20),
            }
            io::stdout().flush().ok();
        }
    }
    out.flush()?;
    drop(out);
    println!("\r  {} MB done          ", done >> 20);
    let hash = hex(&hasher.finalize());
    if hash != sha256 {
        fs::remove_file(&part)?;
        bail!(
            "SHA-256 mismatch for {url}: expected {sha256}, got {hash}. The download was deleted."
        );
    }
    fs::rename(&part, path)?;
    Ok(())
}

pub fn sha256_file(path: &Path) -> anyhow::Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }
    Ok(hex(&hasher.finalize()))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Unpacks a zip into `dest`. Every entry must be a plain file or folder
/// inside `expected_root`; absolute paths, `..`, symlinks and anything
/// outside the root are refused (zip-slip).
pub fn extract_zip<R: io::Read + io::Seek>(
    reader: R,
    dest: &Path,
    expected_root: &str,
) -> anyhow::Result<()> {
    let mut archive = zip::ZipArchive::new(reader)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let raw_name = entry.name().map(|n| n.into_owned()).unwrap_or_default();
        let Some(relative) = entry.enclosed_name() else {
            bail!("unsafe path in zip: {raw_name:?}");
        };
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            bail!("unsafe path in zip: {raw_name:?}");
        }
        if relative.components().next() != Some(Component::Normal(expected_root.as_ref())) {
            bail!("zip entry {raw_name:?} is outside {expected_root}/");
        }
        if entry.is_symlink() {
            bail!("zip entry {raw_name:?} is a symlink");
        }
        let out_path = dest.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = fs::File::create(&out_path)
            .with_context(|| format!("creating {}", out_path.display()))?;
        io::copy(&mut entry, &mut out)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use zip::write::SimpleFileOptions;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            w.start_file(*name, SimpleFileOptions::default()).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xtask-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sha256_of_known_input() {
        let mut h = Sha256::new();
        h.update(b"abc");
        assert_eq!(
            hex(&h.finalize()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn extracts_a_well_formed_zip() {
        let dir = temp_dir("zip-ok");
        let data = make_zip(&[("root/a.txt", b"hello"), ("root/sub/b.txt", b"world")]);
        extract_zip(Cursor::new(data), &dir, "root").unwrap();
        assert_eq!(fs::read(dir.join("root/a.txt")).unwrap(), b"hello");
        assert_eq!(fs::read(dir.join("root/sub/b.txt")).unwrap(), b"world");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_zip_slip_and_foreign_roots() {
        let dir = temp_dir("zip-bad");
        for name in [
            "../evil.txt",
            "root/../../evil.txt",
            "/etc/evil",
            "other/x.txt",
        ] {
            let data = make_zip(&[("root/ok.txt", b"ok"), (name, b"bad")]);
            let err = extract_zip(Cursor::new(data), &dir, "root");
            assert!(err.is_err(), "{name} was accepted");
        }
        assert!(!dir.parent().unwrap().join("evil.txt").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn asset_selection() {
        let args = |all, small, lgraph| FetchArgs {
            all,
            small,
            lgraph,
            dir: "models".into(),
            from: None,
        };
        let lib = libvosk();
        assert_eq!(args(false, false, false).assets(), [lib, MODEL_SMALL]);
        assert_eq!(args(false, false, true).assets(), [lib, MODEL_LGRAPH]);
        assert_eq!(
            args(false, true, true).assets(),
            [lib, MODEL_SMALL, MODEL_LGRAPH]
        );
        assert_eq!(
            args(true, false, false).assets(),
            [lib, MODEL_SMALL, MODEL_LGRAPH]
        );
        assert_eq!(LIBVOSK_WINDOWS.file_name(), "vosk-win64-0.3.45.zip");
        assert_eq!(MODEL_SMALL.file_name(), "vosk-model-small-en-us-0.15.zip");
    }
}
