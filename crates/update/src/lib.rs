//! Updates from GitHub Releases, verified with minisign.
//!
//! An approved network feature (AGENTS.md): at startup, at most once every
//! 24 hours and on a background thread, [`Updater::check_on_startup`] asks
//! the GitHub REST API for the latest release. The request carries no user
//! data: no token, no identifiers, a generic User-Agent. Offline, it fails
//! silently. "Check for updates" in settings is [`Updater::check_now`].
//!
//! Which releases are offered (see [`release`]): only a version newer than
//! the running one; pre-releases only when the running version is itself a
//! pre-release.
//!
//! Installing ([`Updater::start_update`], then [`Updater::install`])
//! downloads the platform's file and its `.minisig` over HTTPS only,
//! verifies the signature against [`PUBLIC_KEY`] and the signed trusted
//! comment ([`signature`]), and then:
//!
//! - Windows: runs the Inno Setup installer silently; the app exits and the
//!   installer starts the new version.
//! - Linux: swaps the unpacked release folder and restarts, only when the
//!   folder is writable by the user.
//!
//! Everything else (development builds, read-only folders, portable copies,
//! a build without a signing key) gets the notice with a link to the
//! release page and never replaces files. See [`install`] for details.
//!
//! The app drives it from the UI thread; listeners registered with
//! [`Updater::on_status`] are called on the worker thread (forward them
//! with `slint::invoke_from_event_loop`).

pub mod install;
pub mod release;
pub mod signature;
pub mod state;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use install::Mode;
use minisign_verify::PublicKey;
pub use semver::Version;
pub use state::{Clock, MemoryStore, SETTINGS_KEY, State, StateStore, SystemClock};

/// The maintainer's minisign public key: the second line of
/// `minisign.pub`. RELEASING.md explains how to make one.
///
/// Key id B7C8EB74A9005EBD. If this were a placeholder, the app would
/// only show the notice with a link and never download or install.
/// Replacing it is a one-line change.
pub const PUBLIC_KEY: &str = "RWS9XgCpdOvIt6ML7ipNRyVCdKxDk75Af0d+tDtTwhvrSzXJ3LWSDlJh";

/// The GitHub repository releases come from.
pub const REPOSITORY: &str = "thevidko/rusty-darts";

/// The User-Agent of every update request: the product, nothing else.
pub const USER_AGENT: &str = "rusty-darts-updater";

/// The platforms with update files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    WindowsX64,
    LinuxX64,
}

impl Platform {
    /// The platform this build runs on, if it has update files.
    pub fn current() -> Option<Platform> {
        if cfg!(all(windows, target_arch = "x86_64")) {
            Some(Platform::WindowsX64)
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            Some(Platform::LinuxX64)
        } else {
            None
        }
    }

    /// The word used in file names, the release marker and trusted
    /// comments.
    pub fn token(self) -> &'static str {
        match self {
            Platform::WindowsX64 => "windows-x86_64",
            Platform::LinuxX64 => "linux-x86_64",
        }
    }

    pub fn exe_name(self) -> &'static str {
        match self {
            Platform::WindowsX64 => "rusty-darts.exe",
            Platform::LinuxX64 => "rusty-darts",
        }
    }
}

/// A release that is newer than the running app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// The release notes (GitHub Markdown), for "What's new".
    pub notes_markdown: String,
    /// The release page.
    pub url: String,
    /// `None` if [`Updater::start_update`] can install it; otherwise why
    /// not, for the user (offer the link instead).
    pub install_blocked: Option<String>,
    /// Hidden by "Later": do not show the home-screen notice. Never set by
    /// a manual check.
    pub snoozed: bool,
    file: Option<release::Asset>,
    signature: Option<release::Asset>,
}

impl Release {
    pub fn can_install(&self) -> bool {
        self.install_blocked.is_none()
    }
}

/// What the updater is doing. Listeners get every change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Nothing checked yet this run, or an automatic check failed
    /// (offline), which is not reported.
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading {
        done: u64,
        total: Option<u64>,
    },
    Verifying,
    /// Downloaded and verified; [`Updater::install`] applies it.
    ReadyToInstall(Release),
    /// A message for the user.
    Failed(String),
}

/// What the app must do after [`Updater::install`] succeeded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterInstall {
    /// Windows: the installer is running. Quit now (it closes the app
    /// otherwise) and do not restart; the installer starts the new version.
    Exit,
    /// Linux: the new version is in place. Quit the event loop, then call
    /// [`install::relaunch`] with this path.
    Restart(PathBuf),
}

/// Everything the updater needs to know about this copy of the app.
#[derive(Debug, Clone)]
pub struct Config {
    pub current: Version,
    /// `https://api.github.com/repos/<owner>/<repo>`.
    pub api_base: String,
    pub platform: Option<Platform>,
    pub mode: Mode,
    /// `None` while [`PUBLIC_KEY`] is the placeholder: never install.
    pub public_key: Option<PublicKey>,
    /// Where update files are downloaded (a temporary folder).
    pub download_dir: PathBuf,
    /// Refuse plain http, redirects included. Only tests turn it off.
    pub https_only: bool,
}

impl Config {
    /// The configuration for the running app.
    pub fn for_this_app() -> Config {
        let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("crate version is semver");
        let platform = Platform::current();
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf));
        Config {
            mode: install::detect(exe_dir.as_deref(), &current, platform),
            current,
            api_base: format!("https://api.github.com/repos/{REPOSITORY}"),
            platform,
            public_key: signature::parse_public_key(PUBLIC_KEY),
            download_dir: default_download_dir(),
            https_only: true,
        }
    }

    /// The releases page, used when a release has no usable link.
    fn releases_page(&self) -> String {
        format!("https://github.com/{REPOSITORY}/releases")
    }
}

/// `<temp>/rusty-darts-update`.
pub fn default_download_dir() -> PathBuf {
    std::env::temp_dir().join("rusty-darts-update")
}

/// Call once at startup, before anything else: removes what an earlier
/// update left behind (the previous Linux folder, finished downloads).
pub fn cleanup_after_update() {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("crate version is semver");
    install::cleanup(exe_dir.as_deref(), &default_download_dir(), &current);
}

type Listener = Box<dyn Fn(&Status) + Send + Sync>;

/// A verified update waiting for [`Updater::install`].
#[derive(Debug, Clone)]
enum Ready {
    Windows {
        setup: PathBuf,
        signature: String,
        all_users: bool,
    },
    Linux {
        staged: PathBuf,
        dir: PathBuf,
    },
}

struct Inner {
    config: Config,
    store: Box<dyn StateStore>,
    clock: Box<dyn Clock>,
    status: Mutex<Status>,
    /// The last release found, so a failed download can be retried.
    release: Mutex<Option<Release>>,
    ready: Mutex<Option<(Release, Ready)>>,
    listeners: Mutex<Vec<Listener>>,
    busy: AtomicBool,
    cancel: AtomicBool,
}

/// The update service. Cheap to clone; all clones share one state.
#[derive(Clone)]
pub struct Updater {
    inner: Arc<Inner>,
}

impl Updater {
    pub fn new(config: Config, store: Box<dyn StateStore>, clock: Box<dyn Clock>) -> Updater {
        Updater {
            inner: Arc::new(Inner {
                config,
                store,
                clock,
                status: Mutex::new(Status::Idle),
                release: Mutex::new(None),
                ready: Mutex::new(None),
                listeners: Mutex::new(Vec::new()),
                busy: AtomicBool::new(false),
                cancel: AtomicBool::new(false),
            }),
        }
    }

    /// The updater for the running app, keeping its state in `store`.
    pub fn for_this_app(store: Box<dyn StateStore>) -> Updater {
        Updater::new(Config::for_this_app(), store, Box::new(SystemClock))
    }

    pub fn config(&self) -> &Config {
        &self.inner.config
    }

    /// Calls `f` on every status change, on whichever thread made it.
    pub fn on_status(&self, f: impl Fn(&Status) + Send + Sync + 'static) {
        if let Ok(mut l) = self.inner.listeners.lock() {
            l.push(Box::new(f));
        }
    }

    pub fn status(&self) -> Status {
        self.inner.status()
    }

    /// The settings switch: check automatically at startup.
    pub fn enabled(&self) -> bool {
        self.inner.store.load().enabled
    }

    pub fn set_enabled(&self, enabled: bool) {
        let mut s = self.inner.store.load();
        s.enabled = enabled;
        self.inner.store.save(&s);
    }

    /// True while a check or download runs.
    pub fn is_busy(&self) -> bool {
        self.inner.busy.load(Ordering::SeqCst)
    }

    /// The automatic check: in the background, only if enabled and the
    /// last check is at least 24 hours old. Offline or any other failure
    /// is silent ([`Status::Idle`]). Returns whether a check started.
    pub fn check_on_startup(&self) -> bool {
        let now = self.inner.clock.now();
        if !self.inner.store.load().check_due(now) {
            return false;
        }
        self.spawn(|inner| {
            inner.check(false);
        })
    }

    /// "Check for updates": in the background, regardless of the switch,
    /// the 24-hour limit and "Later". Failures are reported.
    pub fn check_now(&self) -> bool {
        self.spawn(|inner| {
            inner.check(true);
        })
    }

    /// The check on the calling thread (tests, scripts). `manual` as in
    /// [`check_now`](Self::check_now); an automatic check ignores the
    /// throttle here, the caller decides.
    pub fn check_blocking(&self, manual: bool) -> Status {
        if !self.try_begin() {
            return self.status();
        }
        let s = self.inner.check(manual);
        self.inner.busy.store(false, Ordering::SeqCst);
        s
    }

    /// "Later": hides `version` from the home screen for 7 days.
    pub fn snooze(&self, version: &Version) {
        let now = self.inner.clock.now();
        let mut s = self.inner.store.load();
        s.snoozed = Some(state::Snooze {
            version: version.to_string(),
            until: now + state::SNOOZE_SECS,
        });
        self.inner.store.save(&s);
        let current = self.status();
        if let Status::Available(mut r) = current
            && &r.version == version
        {
            r.snoozed = true;
            self.inner.set_status(Status::Available(r));
        }
    }

    /// Downloads and verifies the available release in the background,
    /// reporting progress, then [`Status::ReadyToInstall`] or
    /// [`Status::Failed`]. An interrupted download resumes when this is
    /// called again. Returns whether it started.
    pub fn start_update(&self) -> bool {
        self.inner.cancel.store(false, Ordering::SeqCst);
        self.spawn(|inner| {
            inner.download();
        })
    }

    /// [`start_update`](Self::start_update) on the calling thread.
    pub fn download_blocking(&self) -> Status {
        self.inner.cancel.store(false, Ordering::SeqCst);
        if !self.try_begin() {
            return self.status();
        }
        let s = self.inner.download();
        self.inner.busy.store(false, Ordering::SeqCst);
        s
    }

    /// Stops a running download; the partial file is deleted.
    pub fn cancel(&self) {
        self.inner.cancel.store(true, Ordering::SeqCst);
    }

    /// Applies a verified update (see [`AfterInstall`]). Call it from the
    /// UI when the user confirms, after saving anything unsaved.
    pub fn install(&self) -> Result<AfterInstall, String> {
        let result = self.inner.install();
        if let Err(e) = &result {
            self.inner.set_status(Status::Failed(e.clone()));
        }
        result
    }

    fn try_begin(&self) -> bool {
        self.inner
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    fn spawn(&self, job: impl FnOnce(&Inner) + Send + 'static) -> bool {
        if !self.try_begin() {
            return false;
        }
        let inner = self.inner.clone();
        let started = std::thread::Builder::new()
            .name("updates".into())
            .spawn(move || {
                job(&inner);
                inner.busy.store(false, Ordering::SeqCst);
            })
            .is_ok();
        if !started {
            self.inner.busy.store(false, Ordering::SeqCst);
        }
        started
    }
}

/// Why a request to the API failed.
#[derive(Debug)]
enum FetchError {
    /// No release at all (404), or a private repository.
    NoRelease,
    Other(String),
}

impl Inner {
    fn status(&self) -> Status {
        self.status
            .lock()
            .map(|s| s.clone())
            .unwrap_or(Status::Idle)
    }

    fn set_status(&self, status: Status) {
        if let Ok(mut s) = self.status.lock() {
            *s = status.clone();
        }
        if let Ok(listeners) = self.listeners.lock() {
            for l in listeners.iter() {
                l(&status);
            }
        }
    }

    fn agent(&self) -> ureq::Agent {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .https_only(self.config.https_only)
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent(USER_AGENT)
            .build()
            .into()
    }

    fn fetch_releases(&self) -> Result<Vec<release::ApiRelease>, FetchError> {
        let prerelease_app = !self.config.current.pre.is_empty();
        let url = if prerelease_app {
            format!("{}/releases?per_page=30", self.config.api_base)
        } else {
            format!("{}/releases/latest", self.config.api_base)
        };
        let response = self
            .agent()
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .call()
            .map_err(|e| FetchError::Other(format!("could not reach GitHub ({e})")))?;
        match response.status().as_u16() {
            200 => {}
            404 => return Err(FetchError::NoRelease),
            s => {
                return Err(FetchError::Other(format!(
                    "GitHub answered HTTP {s}; try again later"
                )));
            }
        }
        let body = response
            .into_body()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| FetchError::Other(format!("could not read GitHub's answer ({e})")))?;
        let bad = |e: serde_json::Error| FetchError::Other(format!("unexpected answer ({e})"));
        if prerelease_app {
            serde_json::from_str(&body).map_err(bad)
        } else {
            serde_json::from_str(&body).map(|r| vec![r]).map_err(bad)
        }
    }

    fn check(&self, manual: bool) -> Status {
        self.set_status(Status::Checking);
        let releases = match self.fetch_releases() {
            Ok(r) => r,
            Err(FetchError::NoRelease) => Vec::new(),
            Err(FetchError::Other(message)) => {
                let s = if manual {
                    Status::Failed(format!("Could not check for updates: {message}."))
                } else {
                    Status::Idle
                };
                self.set_status(s.clone());
                return s;
            }
        };
        let now = self.clock.now();
        let mut state = self.store.load();
        state.last_check = Some(now);
        self.store.save(&state);

        let Some((version, api)) = release::choose(&self.config.current, &releases) else {
            self.set_status(Status::UpToDate);
            return Status::UpToDate;
        };
        let snoozed = !manual && state.is_snoozed(&version, now);
        let release = self.describe(version, &api, snoozed);
        if let Ok(mut r) = self.release.lock() {
            *r = Some(release.clone());
        }
        let s = Status::Available(release);
        self.set_status(s.clone());
        s
    }

    fn describe(&self, version: Version, api: &release::ApiRelease, snoozed: bool) -> Release {
        let assets = self
            .config
            .platform
            .and_then(|p| release::find_assets(api, &version, p));
        let blocked = if self.config.public_key.is_none() {
            Some(
                "Automatic installation is turned off in this build (no update signing key). \
                 Download the new version from the release page."
                    .to_owned(),
            )
        } else if let Mode::NoticeOnly(reason) = &self.config.mode {
            Some(reason.clone())
        } else if assets.is_none() {
            Some(
                "This release has no signed file for this system; see the release page.".to_owned(),
            )
        } else {
            None
        };
        let url = if api.html_url.starts_with("https://") {
            api.html_url.clone()
        } else {
            self.config.releases_page()
        };
        Release {
            snoozed,
            version,
            notes_markdown: api.body.clone().unwrap_or_default(),
            url,
            install_blocked: blocked,
            file: assets.map(|a| a.0.clone()),
            signature: assets.map(|a| a.1.clone()),
        }
    }

    fn fail(&self, message: String) -> Status {
        let s = Status::Failed(message);
        self.set_status(s.clone());
        s
    }

    fn download(&self) -> Status {
        let Some(release) = self.release.lock().ok().and_then(|r| r.clone()) else {
            return self.fail("There is no update to install; check for updates first.".into());
        };
        if let Some(reason) = &release.install_blocked {
            return self.fail(reason.clone());
        }
        let (Some(file), Some(sig_asset), Some(platform), Some(key)) = (
            release.file.clone(),
            release.signature.clone(),
            self.config.platform,
            self.config.public_key.clone(),
        ) else {
            return self.fail("This release cannot be installed automatically.".into());
        };
        if release.version <= self.config.current {
            return self.fail(format!(
                "Version {} is not newer than this one ({}).",
                release.version, self.config.current
            ));
        }
        let dir = &self.config.download_dir;
        let dest = dir.join(&file.name);
        let sig_dest = dir.join(&sig_asset.name);
        let download = |url: &str, dest: &Path, size: Option<u64>, progress: bool| {
            let job = darts_download::FileDownload {
                url: url.to_owned(),
                dest: dest.to_path_buf(),
                size,
                sha256: None,
                https_only: self.config.https_only,
            };
            darts_download::download_file(&job, &self.cancel, &mut |e| {
                if progress && let darts_download::Event::Progress { done, total } = e {
                    self.set_status(Status::Downloading { done, total });
                }
            })
        };

        // The signature first: it is tiny, and always fetched fresh.
        let _ = std::fs::remove_file(&sig_dest);
        if let Err(e) = download(&sig_asset.browser_download_url, &sig_dest, None, false) {
            return self.fail(format!("Could not download the update's signature: {e}"));
        }
        let signature = match std::fs::read_to_string(&sig_dest) {
            Ok(s) => s,
            Err(e) => return self.fail(format!("Could not read the update's signature: {e}")),
        };
        let size = Some(file.size).filter(|&s| s > 0);
        self.set_status(Status::Downloading {
            done: 0,
            total: size,
        });
        if let Err(e) = download(&file.browser_download_url, &dest, size, true) {
            return match e {
                darts_download::Error::Cancelled => self.fail("The download was cancelled.".into()),
                e => self.fail(format!("The update could not be downloaded: {e}")),
            };
        }

        self.set_status(Status::Verifying);
        let expected = signature::Expected {
            version: &release.version,
            platform,
            file_name: &file.name,
        };
        if let Err(e) = signature::verify_file(&key, &dest, &signature, &expected) {
            let _ = std::fs::remove_file(&dest);
            let _ = std::fs::remove_file(&sig_dest);
            return self.fail(format!(
                "The update was rejected because {e}. The downloaded file was deleted and \
                 nothing was installed."
            ));
        }

        let ready = match &self.config.mode {
            Mode::WindowsInstaller { all_users, .. } => Ready::Windows {
                setup: dest,
                signature,
                all_users: *all_users,
            },
            Mode::LinuxFolder { dir: install_dir } => {
                let Some(staging) = install::staging_dir(install_dir) else {
                    return self.fail("The app's folder has no name.".into());
                };
                let top = dest
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_suffix(".tar.gz"))
                    .unwrap_or_default()
                    .to_owned();
                match install::unpack_tarball(&dest, &staging, &top, &release.version, platform) {
                    Ok(staged) => {
                        let _ = std::fs::remove_file(&dest);
                        Ready::Linux {
                            staged,
                            dir: install_dir.clone(),
                        }
                    }
                    Err(e) => {
                        let _ = std::fs::remove_dir_all(&staging);
                        return self.fail(format!("The update could not be unpacked: {e}"));
                    }
                }
            }
            Mode::NoticeOnly(reason) => return self.fail(reason.clone()),
        };
        if let Ok(mut r) = self.ready.lock() {
            *r = Some((release.clone(), ready));
        }
        let s = Status::ReadyToInstall(release);
        self.set_status(s.clone());
        s
    }

    fn install(&self) -> Result<AfterInstall, String> {
        let Some((release, ready)) = self.ready.lock().ok().and_then(|r| r.clone()) else {
            return Err("No verified update is waiting to be installed.".into());
        };
        if release.version <= self.config.current {
            return Err("Refusing to install an older or equal version.".into());
        }
        match ready {
            Ready::Windows {
                setup,
                signature,
                all_users,
            } => {
                // Verify again right before running it.
                let (Some(key), Some(platform)) =
                    (self.config.public_key.clone(), self.config.platform)
                else {
                    return Err("This build cannot verify updates.".into());
                };
                let name = setup
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_owned();
                let expected = signature::Expected {
                    version: &release.version,
                    platform,
                    file_name: &name,
                };
                if let Err(e) = signature::verify_file(&key, &setup, &signature, &expected) {
                    let _ = std::fs::remove_file(&setup);
                    return Err(format!(
                        "The installer was rejected because {e}. It was deleted."
                    ));
                }
                install::launch_installer(&setup, all_users)
                    .map_err(|e| format!("Could not start the installer: {e}"))?;
                Ok(AfterInstall::Exit)
            }
            Ready::Linux { staged, dir } => {
                install::swap_in(&staged, &dir)?;
                if let Some(staging) = staged.parent() {
                    let _ = std::fs::remove_dir_all(staging);
                }
                if let Ok(mut r) = self.ready.lock() {
                    *r = None;
                }
                let exe = self
                    .config
                    .platform
                    .map_or("rusty-darts", Platform::exe_name);
                Ok(AfterInstall::Restart(dir.join(exe)))
            }
        }
    }
}

#[cfg(test)]
mod tests;
