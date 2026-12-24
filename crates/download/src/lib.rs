//! Optional downloads (larger speech models, later voice packs) and plain
//! file downloads for updates ([`download_file`]).
//!
//! The app works fully offline without any of this; a download only
//! happens when the user starts one. A [`Job`] names a zip by URL and
//! SHA-256. [`spawn`] fetches it on a worker thread:
//!
//! 1. download into `<downloads>/<id>.zip.part`, resuming an earlier
//!    partial file with an HTTP `Range` request,
//! 2. check the SHA-256 (a mismatch deletes the file),
//! 3. unpack into a staging folder, refusing absolute paths, `..`,
//!    symlinks and anything outside the expected top-level folder,
//! 4. move the folder into place with a rename, so a half-unpacked model
//!    is never visible, and write a `.verified-sha256` marker.
//!
//! Progress, the result and errors arrive as [`Event`]s. [`Handle::cancel`]
//! stops the job and deletes the partial file; a network failure keeps it
//! so the next attempt resumes.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use sha2::{Digest, Sha256};

/// Written into an installed folder: the SHA-256 of the zip it came from.
pub const MARKER: &str = ".verified-sha256";

/// One download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// Stable id, used for file names (`<id>.zip.part`).
    pub id: String,
    pub url: String,
    /// Expected SHA-256 of the zip, lowercase hex.
    pub sha256: String,
    /// Expected size of the zip in bytes, if known (for progress before
    /// the server answers, and to drop an oversized partial file).
    pub size: Option<u64>,
    /// The single top-level folder inside the zip. It becomes
    /// `<install_dir>/<root>`.
    pub root: String,
    /// A file, relative to `root`, that must exist after unpacking.
    pub check_file: String,
    /// Where partial downloads are kept.
    pub downloads_dir: PathBuf,
    /// Where the unpacked folder goes.
    pub install_dir: PathBuf,
}

impl Job {
    /// The partial download.
    pub fn part_path(&self) -> PathBuf {
        self.downloads_dir.join(format!("{}.zip.part", self.id))
    }

    /// The installed folder.
    pub fn target(&self) -> PathBuf {
        self.install_dir.join(&self.root)
    }

    /// Bytes already downloaded by an earlier, unfinished attempt.
    pub fn partial_bytes(&self) -> Option<u64> {
        fs::metadata(self.part_path())
            .ok()
            .map(|m| m.len())
            .filter(|&n| n > 0)
    }

    /// Deletes an unfinished download.
    pub fn remove_partial(&self) -> io::Result<()> {
        match fs::remove_file(self.part_path()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    }

    /// True if the folder is installed and came from a zip with this
    /// job's hash.
    pub fn is_installed(&self) -> bool {
        is_installed(&self.target(), &self.check_file, &self.sha256)
    }
}

/// True if `dir` contains `check_file` and a marker naming `sha256`.
pub fn is_installed(dir: &Path, check_file: &str, sha256: &str) -> bool {
    dir.join(check_file).is_file()
        && fs::read_to_string(dir.join(MARKER)).is_ok_and(|s| s.trim() == sha256)
}

/// What a running job reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Bytes of the zip on disk so far, including a resumed part.
    Progress {
        done: u64,
        total: Option<u64>,
    },
    /// Download complete, checking the hash.
    Verifying,
    /// Hash correct, unpacking.
    Unpacking,
    /// Installed in `dir`.
    Finished {
        dir: PathBuf,
    },
    /// Stopped by [`Handle::cancel`]; the partial file was deleted.
    Cancelled,
    Failed(Error),
}

/// Why a job failed. The messages are meant for the user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("could not reach the download server ({0}). Check the internet connection.")]
    Network(String),
    #[error("the server answered HTTP {status} for {url}")]
    Http { status: u16, url: String },
    #[error(
        "the download stopped after {} of {} ({message}). Start it again to resume.",
        mb(*done),
        total.map(mb).unwrap_or_else(|| "?".into())
    )]
    Interrupted {
        done: u64,
        total: Option<u64>,
        message: String,
    },
    #[error(
        "the downloaded file is not the expected one (SHA-256 {got}, expected {expected}). It was deleted."
    )]
    HashMismatch { expected: String, got: String },
    #[error("the archive is unsafe or malformed: {0}")]
    BadArchive(String),
    #[error("{what}: {message}")]
    Io { what: String, message: String },
    #[error("cancelled")]
    Cancelled,
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

fn io_err(what: impl std::fmt::Display, path: &Path) -> impl FnOnce(io::Error) -> Error {
    let what = format!("{what} {}", path.display());
    move |e| Error::Io {
        what,
        message: e.to_string(),
    }
}

/// A running job.
pub struct Handle {
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    /// Asks the job to stop. It reports [`Event::Cancelled`] soon after,
    /// unless it already finished.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Waits for the worker thread.
    pub fn join(mut self) {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Runs `job` on a new thread. `sink` receives every event; the last one
/// is always `Finished`, `Cancelled` or `Failed`.
pub fn spawn(job: Job, mut sink: impl FnMut(Event) + Send + 'static) -> Handle {
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let thread = std::thread::Builder::new()
        .name(format!("download-{}", job.id))
        .spawn(move || {
            let last = match run(&job, &flag, &mut sink) {
                Ok(dir) => Event::Finished { dir },
                Err(Error::Cancelled) => Event::Cancelled,
                Err(e) => Event::Failed(e),
            };
            sink(last);
        })
        .ok();
    if thread.is_none() {
        // Could not start a thread at all; nothing ran, nothing to clean.
        cancel.store(true, Ordering::SeqCst);
    }
    Handle { cancel, thread }
}

/// Runs `job` on the calling thread. `sink` receives progress events only
/// (not the final one). Returns the installed folder.
pub fn run(job: &Job, cancel: &AtomicBool, sink: &mut dyn FnMut(Event)) -> Result<PathBuf, Error> {
    let zip = fetch(job, cancel, sink)?;
    if cancel.load(Ordering::SeqCst) {
        let _ = fs::remove_file(&zip);
        return Err(Error::Cancelled);
    }
    sink(Event::Unpacking);
    let result = install(job, &zip);
    let _ = fs::remove_file(&zip);
    result
}

fn agent(https_only: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        // Also applies to every redirect: an https URL that redirects to
        // http fails instead of downgrading.
        .https_only(https_only)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .user_agent(concat!("rusty-darts/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

const PROGRESS_STEP: u64 = 256 * 1024;

/// Downloads and verifies; returns the path of the complete zip.
fn fetch(job: &Job, cancel: &AtomicBool, sink: &mut dyn FnMut(Event)) -> Result<PathBuf, Error> {
    let file = FileDownload {
        url: job.url.clone(),
        dest: job.downloads_dir.join(format!("{}.zip", job.id)),
        size: job.size,
        sha256: Some(job.sha256.clone()),
        https_only: false,
    };
    debug_assert_eq!(file.part_path(), job.part_path());
    download_file(&file, cancel, sink)
}

/// One file to download as is (no unpacking), e.g. an update installer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDownload {
    pub url: String,
    /// Where the complete file goes. The partial download is kept beside
    /// it as `<dest>.part` and resumed by the next attempt.
    pub dest: PathBuf,
    /// Expected size in bytes, if known.
    pub size: Option<u64>,
    /// Expected SHA-256 (lowercase hex). `None` skips the check, for files
    /// verified otherwise (a signature).
    pub sha256: Option<String>,
    /// Refuse plain `http://`, also in redirects.
    pub https_only: bool,
}

impl FileDownload {
    /// The partial download, `<dest>.part`.
    pub fn part_path(&self) -> PathBuf {
        let mut name = self.dest.file_name().unwrap_or_default().to_os_string();
        name.push(".part");
        self.dest.with_file_name(name)
    }
}

/// Downloads one file on the calling thread, resuming an earlier partial
/// download with an HTTP `Range` request. `sink` receives
/// [`Event::Progress`] and [`Event::Verifying`]. Returns `dest`.
///
/// A network failure keeps the partial file (the next call resumes);
/// cancelling or a hash mismatch deletes it.
pub fn download_file(
    file: &FileDownload,
    cancel: &AtomicBool,
    sink: &mut dyn FnMut(Event),
) -> Result<PathBuf, Error> {
    fetch_to(file, cancel, sink, true)
}

fn fetch_to(
    job: &FileDownload,
    cancel: &AtomicBool,
    sink: &mut dyn FnMut(Event),
    allow_restart: bool,
) -> Result<PathBuf, Error> {
    let dir = job.dest.parent().map(Path::to_path_buf).unwrap_or_default();
    if !dir.as_os_str().is_empty() {
        fs::create_dir_all(&dir).map_err(io_err("cannot create", &dir))?;
    }
    let part = job.part_path();
    let mut have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if job.size.is_some_and(|size| have > size) {
        let _ = fs::remove_file(&part);
        have = 0;
    }

    let mut hasher = Sha256::new();
    if have > 0 && job.sha256.is_some() {
        hash_existing(&part, have, &mut hasher, cancel)?;
    }

    let complete = have > 0 && job.size == Some(have);
    if !complete {
        let mut request = agent(job.https_only)
            .get(&job.url)
            .header("Accept-Encoding", "identity");
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let response = request.call().map_err(|e| Error::Network(e.to_string()))?;
        let status = response.status().as_u16();
        let resumed = match status {
            206 if have > 0 => {
                let range = response
                    .headers()
                    .get("content-range")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if !range.starts_with(&format!("bytes {have}-")) {
                    let _ = fs::remove_file(&part);
                    return Err(Error::Network(format!(
                        "the server resumed at the wrong place ({range:?})"
                    )));
                }
                true
            }
            200 => false,
            416 if have > 0 && allow_restart => {
                // Our partial file does not fit the server's: start over.
                let _ = fs::remove_file(&part);
                return fetch_to(job, cancel, sink, false);
            }
            _ => {
                return Err(Error::Http {
                    status,
                    url: job.url.clone(),
                });
            }
        };
        if !resumed {
            have = 0;
            hasher = Sha256::new();
        }
        let body = response.into_body();
        let total = body.content_length().map(|n| n + have).or(job.size);
        let mut file = if resumed {
            OpenOptions::new().append(true).open(&part)
        } else {
            File::create(&part)
        }
        .map_err(io_err("cannot write", &part))?;

        let mut reader = body.into_reader();
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = have;
        let mut reported = 0;
        sink(Event::Progress { done, total });
        loop {
            if cancel.load(Ordering::SeqCst) {
                drop(file);
                let _ = fs::remove_file(&part);
                return Err(Error::Cancelled);
            }
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    let _ = file.flush();
                    return Err(Error::Interrupted {
                        done,
                        total,
                        message: e.to_string(),
                    });
                }
            };
            file.write_all(&buf[..n])
                .map_err(io_err("cannot write", &part))?;
            hasher.update(&buf[..n]);
            done += n as u64;
            if done - reported >= PROGRESS_STEP {
                reported = done;
                sink(Event::Progress { done, total });
            }
        }
        file.flush().map_err(io_err("cannot write", &part))?;
        drop(file);
        sink(Event::Progress { done, total });
        if let Some(t) = total
            && done < t
        {
            return Err(Error::Interrupted {
                done,
                total,
                message: "connection closed early".into(),
            });
        }
    }

    sink(Event::Verifying);
    if let Some(expected) = &job.sha256 {
        let got = hex(&hasher.finalize());
        if !got.eq_ignore_ascii_case(expected) {
            let _ = fs::remove_file(&part);
            return Err(Error::HashMismatch {
                expected: expected.clone(),
                got,
            });
        }
    }
    let _ = fs::remove_file(&job.dest);
    fs::rename(&part, &job.dest).map_err(io_err("cannot rename", &part))?;
    Ok(job.dest.clone())
}

fn hash_existing(
    path: &Path,
    len: u64,
    hasher: &mut Sha256,
    cancel: &AtomicBool,
) -> Result<(), Error> {
    let mut file = File::open(path).map_err(io_err("cannot read", path))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut left = len;
    while left > 0 {
        if cancel.load(Ordering::SeqCst) {
            return Err(Error::Cancelled);
        }
        let want = buf.len().min(left as usize);
        let n = file
            .read(&mut buf[..want])
            .map_err(io_err("cannot read", path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        left -= n as u64;
    }
    Ok(())
}

/// Unpacks a verified zip and moves its folder into place.
fn install(job: &Job, zip: &Path) -> Result<PathBuf, Error> {
    fs::create_dir_all(&job.install_dir).map_err(io_err("cannot create", &job.install_dir))?;
    let staging = job.install_dir.join(format!(".unpack-{}", job.id));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(io_err("cannot create", &staging))?;
    let result = (|| {
        let file = File::open(zip).map_err(io_err("cannot open", zip))?;
        extract_zip(BufReader::new(file), &staging, &job.root)?;
        let unpacked = staging.join(&job.root);
        if !unpacked.join(&job.check_file).is_file() {
            return Err(Error::BadArchive(format!(
                "{}/{} is missing",
                job.root, job.check_file
            )));
        }
        fs::write(unpacked.join(MARKER), format!("{}\n", job.sha256))
            .map_err(io_err("cannot write in", &unpacked))?;
        replace_dir(&unpacked, &job.target(), &job.install_dir, &job.id)
    })();
    let _ = fs::remove_dir_all(&staging);
    result.map(|()| job.target())
}

/// Moves `from` to `to`, replacing an existing `to`. Windows cannot rename
/// over a folder, so the old one is moved aside first and restored if the
/// move fails.
fn replace_dir(from: &Path, to: &Path, parent: &Path, id: &str) -> Result<(), Error> {
    let old = parent.join(format!(".old-{id}"));
    let _ = fs::remove_dir_all(&old);
    let had_old = to.exists();
    if had_old {
        fs::rename(to, &old).map_err(io_err("cannot move aside", to))?;
    }
    if let Err(e) = fs::rename(from, to) {
        if had_old {
            let _ = fs::rename(&old, to);
        }
        return Err(io_err("cannot move into place", to)(e));
    }
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

/// Unpacks a zip into `dest`. Every entry must be a plain file or folder
/// inside `root`; absolute paths, `..`, symlinks and anything outside
/// `root` are refused (zip-slip).
pub fn extract_zip<R: Read + Seek>(reader: R, dest: &Path, root: &str) -> Result<(), Error> {
    let bad = |m: String| Error::BadArchive(m);
    let mut archive = zip::ZipArchive::new(reader).map_err(|e| bad(e.to_string()))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| bad(e.to_string()))?;
        let raw = entry.name().map(|n| n.into_owned()).unwrap_or_default();
        let Some(relative) = entry.enclosed_name() else {
            return Err(bad(format!("unsafe path {raw:?}")));
        };
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(bad(format!("unsafe path {raw:?}")));
        }
        if relative.components().next() != Some(Component::Normal(root.as_ref())) {
            return Err(bad(format!("{raw:?} is outside {root}/")));
        }
        if entry.is_symlink() {
            return Err(bad(format!("{raw:?} is a symlink")));
        }
        let out = dest.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(io_err("cannot create", &out))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(io_err("cannot create", parent))?;
        }
        let mut file = File::create(&out).map_err(io_err("cannot create", &out))?;
        io::copy(&mut entry, &mut file).map_err(io_err("cannot unpack", &out))?;
    }
    Ok(())
}

/// The SHA-256 of a file, lowercase hex.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests;
