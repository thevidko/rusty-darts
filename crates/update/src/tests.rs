//! Update checks, verification and installs against a tiny HTTP server on
//! 127.0.0.1, with a throwaway signing key. No internet.

use super::*;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicUsize;

use ed25519_dalek::Signer;

// ---- A throwaway minisign key (tests only) ----

/// Signs like `minisign -S` (pre-hashed Ed25519) with a fixed test key.
struct TestKey {
    signing: ed25519_dalek::SigningKey,
    key_id: [u8; 8],
}

impl TestKey {
    fn new(seed: u8) -> TestKey {
        TestKey {
            signing: ed25519_dalek::SigningKey::from_bytes(&[seed; 32]),
            key_id: [seed, 1, 2, 3, 4, 5, 6, 7],
        }
    }

    /// The public key line of `minisign.pub`.
    fn public_base64(&self) -> String {
        let mut bin = b"Ed".to_vec();
        bin.extend_from_slice(&self.key_id);
        bin.extend_from_slice(&self.signing.verifying_key().to_bytes());
        base64(&bin)
    }

    fn public(&self) -> PublicKey {
        signature::parse_public_key(&self.public_base64()).unwrap()
    }

    /// A `.minisig` file for `data` with this trusted comment.
    fn sign(&self, data: &[u8], trusted_comment: &str) -> String {
        use blake2::Digest;
        let hash = blake2::Blake2b512::digest(data);
        let sig = self.signing.sign(&hash).to_bytes();
        let mut line = b"ED".to_vec();
        line.extend_from_slice(&self.key_id);
        line.extend_from_slice(&sig);
        let global = [&sig[..], trusted_comment.as_bytes()].concat();
        let global_sig = self.signing.sign(&global).to_bytes();
        format!(
            "untrusted comment: signature from a test key\n{}\ntrusted comment: {trusted_comment}\n{}\n",
            base64(&line),
            base64(&global_sig)
        )
    }
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

// ---- The test server ----

#[derive(Clone, Default)]
struct Route {
    status: u16,
    body: Vec<u8>,
    /// Close after this many body bytes, once.
    cut_after: Option<usize>,
}

#[derive(Default)]
struct Routes {
    map: HashMap<String, Route>,
    /// "<path> <range>" of every request.
    log: Vec<String>,
}

struct Server {
    base: String,
    routes: Arc<Mutex<Routes>>,
}

impl Server {
    fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let routes = Arc::new(Mutex::new(Routes::default()));
        let r = routes.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let r = r.clone();
                std::thread::spawn(move || {
                    let _ = serve(stream, &r);
                });
            }
        });
        Server { base, routes }
    }

    fn route(&self, path: &str, status: u16, body: &[u8]) {
        self.routes.lock().unwrap().map.insert(
            path.to_owned(),
            Route {
                status,
                body: body.to_vec(),
                cut_after: None,
            },
        );
    }

    fn cut(&self, path: &str, after: usize) {
        if let Some(r) = self.routes.lock().unwrap().map.get_mut(path) {
            r.cut_after = Some(after);
        }
    }

    fn log(&self) -> Vec<String> {
        self.routes.lock().unwrap().log.clone()
    }

    fn api(&self) -> String {
        format!("{}/repos/o/r", self.base)
    }
}

fn serve(mut stream: TcpStream, routes: &Mutex<Routes>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let path = request.split(' ').nth(1).unwrap_or("").to_owned();
    let mut range = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range:") {
            range = v.trim().to_owned();
        }
    }
    let route = {
        let mut r = routes.lock().unwrap();
        r.log.push(format!("{path} {range}").trim_end().to_owned());
        let route = r.map.get(&path).cloned();
        if let Some(x) = r.map.get_mut(&path) {
            x.cut_after = None;
        }
        route
    };
    let Some(route) = route else {
        write!(
            stream,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?;
        return Ok(());
    };
    let start: usize = range
        .strip_prefix("bytes=")
        .and_then(|r| r.strip_suffix('-'))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let body = &route.body[start.min(route.body.len())..];
    if start > 0 {
        write!(
            stream,
            "HTTP/1.1 206 Partial\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{}\r\nConnection: close\r\n\r\n",
            body.len(),
            route.body.len() - 1,
            route.body.len()
        )?;
    } else {
        write!(
            stream,
            "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            route.status,
            body.len()
        )?;
    }
    let send = route.cut_after.map_or(body.len(), |c| c.min(body.len()));
    stream.write_all(&body[..send])?;
    stream.flush()
}

// ---- Fixtures ----

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch() -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let d = std::env::temp_dir().join(format!("darts-update-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

/// A controllable clock.
#[derive(Clone)]
struct TestClock(Arc<Mutex<i64>>);

impl TestClock {
    fn at(t: i64) -> TestClock {
        TestClock(Arc::new(Mutex::new(t)))
    }
    fn set(&self, t: i64) {
        *self.0.lock().unwrap() = t;
    }
}

impl Clock for TestClock {
    fn now(&self) -> i64 {
        *self.0.lock().unwrap()
    }
}

/// Shares one MemoryStore between the updater and the test.
#[derive(Clone, Default)]
struct SharedStore(Arc<MemoryStore>);

impl StateStore for SharedStore {
    fn load(&self) -> State {
        self.0.load()
    }
    fn save(&self, state: &State) {
        self.0.save(state)
    }
}

const T0: i64 = 1_800_000_000;
const DAY: i64 = 24 * 60 * 60;

struct Rig {
    server: Server,
    dir: PathBuf,
    key: TestKey,
    store: SharedStore,
    clock: TestClock,
}

impl Rig {
    fn new() -> Rig {
        Rig {
            server: Server::start(),
            dir: scratch(),
            key: TestKey::new(7),
            store: SharedStore::default(),
            clock: TestClock::at(T0),
        }
    }

    fn config(&self, current: &str, platform: Platform, mode: Mode) -> Config {
        Config {
            current: v(current),
            api_base: self.server.api(),
            platform: Some(platform),
            mode,
            public_key: Some(self.key.public()),
            download_dir: self.dir.join("downloads"),
            https_only: false,
        }
    }

    fn windows_config(&self, current: &str) -> Config {
        self.config(
            current,
            Platform::WindowsX64,
            Mode::WindowsInstaller {
                app_dir: self.dir.join("app"),
                all_users: false,
            },
        )
    }

    fn updater(&self, config: Config) -> Updater {
        Updater::new(
            config,
            Box::new(self.store.clone()),
            Box::new(self.clock.clone()),
        )
    }

    /// Publishes a release with `files` (name, bytes, signature text).
    fn publish(&self, tag: &str, prerelease: bool, files: &[(&str, Vec<u8>, String)]) -> String {
        let assets: Vec<serde_json::Value> = files
            .iter()
            .flat_map(|(name, data, sig)| {
                let path = format!("/dl/{tag}/{name}");
                self.server.route(&path, 200, data);
                self.server
                    .route(&format!("{path}.minisig"), 200, sig.as_bytes());
                [
                    serde_json::json!({
                        "name": name,
                        "browser_download_url": format!("{}{path}", self.server.base),
                        "size": data.len(),
                    }),
                    serde_json::json!({
                        "name": format!("{name}.minisig"),
                        "browser_download_url": format!("{}{path}.minisig", self.server.base),
                        "size": sig.len(),
                    }),
                ]
            })
            .collect();
        serde_json::json!({
            "tag_name": tag,
            "html_url": format!("https://github.com/o/r/releases/tag/{tag}"),
            "body": format!("## What's new in {tag}\n\n- Things."),
            "draft": false,
            "prerelease": prerelease,
            "assets": assets,
        })
        .to_string()
    }

    /// `/releases/latest` answers with this release.
    fn latest(&self, json: &str) {
        self.server
            .route("/repos/o/r/releases/latest", 200, json.as_bytes());
    }

    /// A signed Windows installer release for `version`.
    fn windows_release(&self, version: &str) -> (String, Vec<u8>) {
        let ver = v(version);
        let name = release::asset_name(&ver, Platform::WindowsX64);
        let data = installer_bytes();
        let sig = self.key.sign(
            &data,
            &signature::trusted_comment(&ver, Platform::WindowsX64, &name),
        );
        let json = self.publish(&format!("v{version}"), false, &[(&name, data.clone(), sig)]);
        (json, data)
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// About 400 KB, so a cut lands mid-file.
fn installer_bytes() -> Vec<u8> {
    (0..400_000u32).map(|i| (i * 7 % 251) as u8).collect()
}

fn available(s: &Status) -> &Release {
    match s {
        Status::Available(r) => r,
        other => panic!("expected Available, got {other:?}"),
    }
}

fn failed(s: &Status) -> &str {
    match s {
        Status::Failed(m) => m,
        other => panic!("expected Failed, got {other:?}"),
    }
}

// ---- Versions ----

#[test]
fn a_newer_release_is_offered() {
    let rig = Rig::new();
    rig.latest(&rig.windows_release("0.2.0").0);
    let u = rig.updater(rig.windows_config("0.1.0"));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    u.on_status(move |s| s2.lock().unwrap().push(s.clone()));

    let status = u.check_blocking(false);
    let r = available(&status);
    assert_eq!(r.version, v("0.2.0"));
    assert_eq!(r.url, "https://github.com/o/r/releases/tag/v0.2.0");
    assert!(r.notes_markdown.contains("What's new in v0.2.0"));
    assert!(r.can_install(), "{:?}", r.install_blocked);
    assert!(!r.snoozed);
    assert_eq!(u.status(), status);
    assert_eq!(seen.lock().unwrap()[0], Status::Checking);
    assert_eq!(rig.store.load().last_check, Some(T0));
    assert_eq!(rig.server.log(), ["/repos/o/r/releases/latest"]);
}

#[test]
fn the_same_or_an_older_release_is_not_offered() {
    for (current, latest) in [("0.2.0", "0.2.0"), ("0.3.0", "0.2.0"), ("1.0.0", "0.9.9")] {
        let rig = Rig::new();
        rig.latest(&rig.windows_release(latest).0);
        let u = rig.updater(rig.windows_config(current));
        assert_eq!(
            u.check_blocking(true),
            Status::UpToDate,
            "{current} vs {latest}"
        );
        assert_eq!(rig.store.load().last_check, Some(T0));
    }
}

#[test]
fn no_release_at_all_is_up_to_date() {
    // GitHub answers 404 for a repository without releases (or a private one).
    let rig = Rig::new();
    let u = rig.updater(rig.windows_config("0.1.0"));
    assert_eq!(u.check_blocking(true), Status::UpToDate);
}

#[test]
fn prereleases_only_for_prerelease_apps() {
    assert!(!release::is_offerable(&v("0.1.0"), &v("0.2.0-rc.1"), false));
    assert!(!release::is_offerable(&v("0.1.0"), &v("0.2.0"), true));
    assert!(release::is_offerable(
        &v("0.2.0-rc.1"),
        &v("0.2.0-rc.2"),
        true
    ));
    assert!(release::is_offerable(&v("0.2.0-rc.1"), &v("0.2.0"), false));
    assert!(!release::is_offerable(
        &v("0.2.0-rc.2"),
        &v("0.2.0-rc.1"),
        true
    ));

    // A stable app ignores a pre-release tag even on /latest.
    let rig = Rig::new();
    let json = rig.publish("v0.2.0-rc.1", false, &[]);
    rig.latest(&json);
    let u = rig.updater(rig.windows_config("0.1.0"));
    assert_eq!(u.check_blocking(true), Status::UpToDate);

    // A pre-release app reads the list and takes the newest, drafts aside.
    let rig = Rig::new();
    let list = format!(
        "[{}, {}, {}, {}]",
        rig.publish("v0.2.0-rc.2", true, &[]),
        rig.publish("v0.1.5", false, &[]),
        rig.publish("v0.2.0-rc.1", true, &[]),
        r#"{"tag_name": "v9.0.0", "draft": true}"#,
    );
    rig.server
        .route("/repos/o/r/releases?per_page=30", 200, list.as_bytes());
    let u = rig.updater(rig.windows_config("0.2.0-rc.1"));
    let s = u.check_blocking(true);
    assert_eq!(available(&s).version, v("0.2.0-rc.2"));
    assert_eq!(rig.server.log(), ["/repos/o/r/releases?per_page=30"]);
}

// ---- Offline and the network ----

#[test]
fn offline_is_silent_for_the_automatic_check() {
    // A port nobody listens on.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let rig = Rig::new();
    let mut config = rig.windows_config("0.1.0");
    config.api_base = format!("http://127.0.0.1:{port}/repos/o/r");
    let u = rig.updater(config);
    assert_eq!(u.check_blocking(false), Status::Idle);
    assert_eq!(
        rig.store.load().last_check,
        None,
        "a failed check is retried at the next start"
    );
    let msg = failed(&u.check_blocking(true)).to_owned();
    assert!(msg.contains("Could not check for updates"), "{msg}");
}

#[test]
fn https_only_refuses_a_plain_http_api() {
    let rig = Rig::new();
    rig.latest(&rig.windows_release("0.2.0").0);
    let mut config = rig.windows_config("0.1.0");
    config.https_only = true;
    let u = rig.updater(config);
    assert!(failed(&u.check_blocking(true)).contains("https"));
    assert!(rig.server.log().is_empty(), "nothing was sent");
}

#[test]
fn a_server_error_is_reported_only_when_asked() {
    let rig = Rig::new();
    rig.server
        .route("/repos/o/r/releases/latest", 403, b"rate limited");
    let u = rig.updater(rig.windows_config("0.1.0"));
    assert_eq!(u.check_blocking(false), Status::Idle);
    assert!(failed(&u.check_blocking(true)).contains("HTTP 403"));
}

// ---- Throttle and snooze ----

#[test]
fn the_automatic_check_runs_at_most_once_a_day() {
    let mut s = State::default();
    assert!(s.check_due(T0), "never checked");
    s.last_check = Some(T0);
    assert!(!s.check_due(T0 + DAY - 1));
    assert!(s.check_due(T0 + DAY));
    assert!(
        s.check_due(T0 - 10),
        "a last check in the future is ignored"
    );
    s.enabled = false;
    assert!(!s.check_due(T0 + 10 * DAY), "switched off");

    let rig = Rig::new();
    rig.latest(&rig.windows_release("0.2.0").0);
    let u = rig.updater(rig.windows_config("0.1.0"));
    let wait = |u: &Updater| {
        while u.is_busy() {
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    assert!(u.check_on_startup());
    wait(&u);
    assert!(matches!(u.status(), Status::Available(_)));
    rig.clock.set(T0 + DAY - 60);
    assert!(!u.check_on_startup(), "checked less than 24 h ago");
    rig.clock.set(T0 + DAY);
    assert!(u.check_on_startup());
    wait(&u);
    assert_eq!(rig.server.log().len(), 2);

    rig.clock.set(T0 + 5 * DAY);
    u.set_enabled(false);
    assert!(!u.enabled());
    assert!(!u.check_on_startup(), "switched off");
    assert!(u.check_now(), "a manual check ignores the switch");
    wait(&u);
    assert_eq!(rig.server.log().len(), 3);
}

#[test]
fn later_hides_a_version_for_seven_days() {
    let rig = Rig::new();
    rig.latest(&rig.windows_release("0.2.0").0);
    let u = rig.updater(rig.windows_config("0.1.0"));
    assert!(!available(&u.check_blocking(false)).snoozed);

    u.snooze(&v("0.2.0"));
    assert!(available(&u.status()).snoozed, "the notice hides at once");
    assert_eq!(
        rig.store.load().snoozed,
        Some(state::Snooze {
            version: "0.2.0".into(),
            until: T0 + 7 * DAY
        })
    );

    rig.clock.set(T0 + 3 * DAY);
    assert!(available(&u.check_blocking(false)).snoozed);
    assert!(
        !available(&u.check_blocking(true)).snoozed,
        "a manual check always shows it"
    );
    rig.clock.set(T0 + 7 * DAY);
    assert!(!available(&u.check_blocking(false)).snoozed, "7 days later");

    // A newer version is not hidden by snoozing the old one.
    rig.clock.set(T0 + DAY);
    rig.latest(&rig.windows_release("0.3.0").0);
    let r = u.check_blocking(false);
    assert_eq!(available(&r).version, v("0.3.0"));
    assert!(!available(&r).snoozed);
}

// ---- Download and verification ----

#[test]
fn a_verified_installer_is_ready_to_install() {
    let rig = Rig::new();
    let (json, data) = rig.windows_release("0.2.0");
    rig.latest(&json);
    let u = rig.updater(rig.windows_config("0.1.0"));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    u.on_status(move |s| s2.lock().unwrap().push(s.clone()));
    u.check_blocking(false);
    let s = u.download_blocking();
    assert!(
        matches!(&s, Status::ReadyToInstall(r) if r.version == v("0.2.0")),
        "{s:?}"
    );
    let setup = rig
        .dir
        .join("downloads/rusty-darts-0.2.0-windows-x86_64-setup.exe");
    assert_eq!(fs::read(&setup).unwrap(), data);
    let seen = seen.lock().unwrap();
    assert!(seen.contains(&Status::Verifying));
    assert!(seen.contains(&Status::Downloading {
        done: data.len() as u64,
        total: Some(data.len() as u64)
    }));
}

/// Downloads the release `json` and returns the final status and whether
/// the installer file is still on disk.
fn download_rejected(rig: &Rig, json: &str) -> (String, bool) {
    rig.latest(json);
    let u = rig.updater(rig.windows_config("0.1.0"));
    assert!(available(&u.check_blocking(false)).can_install());
    let s = u.download_blocking();
    let setup = rig
        .dir
        .join("downloads/rusty-darts-0.2.0-windows-x86_64-setup.exe");
    let msg = failed(&s).to_owned();
    assert!(msg.contains("nothing was installed"), "{msg}");
    assert!(u.install().is_err(), "nothing to install");
    (msg, setup.exists())
}

fn windows_name() -> String {
    release::asset_name(&v("0.2.0"), Platform::WindowsX64)
}

#[test]
fn a_changed_file_is_rejected_and_deleted() {
    let rig = Rig::new();
    let data = installer_bytes();
    let name = windows_name();
    let sig = rig.key.sign(
        &data,
        &signature::trusted_comment(&v("0.2.0"), Platform::WindowsX64, &name),
    );
    let mut tampered = data.clone();
    tampered[1000] ^= 1;
    let json = rig.publish("v0.2.0", false, &[(&name, tampered, sig)]);
    let (msg, exists) = download_rejected(&rig, &json);
    assert!(msg.contains("does not match the file"), "{msg}");
    assert!(!exists, "deleted");
}

#[test]
fn a_signature_from_another_key_is_rejected() {
    let rig = Rig::new();
    let data = installer_bytes();
    let name = windows_name();
    let other = TestKey::new(9);
    let sig = other.sign(
        &data,
        &signature::trusted_comment(&v("0.2.0"), Platform::WindowsX64, &name),
    );
    let json = rig.publish("v0.2.0", false, &[(&name, data, sig)]);
    let (msg, exists) = download_rejected(&rig, &json);
    assert!(msg.contains("different key"), "{msg}");
    assert!(!exists);

    // Same key id, different key: the signature itself fails.
    let mut impostor = TestKey::new(9);
    impostor.key_id = rig.key.key_id;
    let data = installer_bytes();
    let sig = impostor.sign(
        &data,
        &signature::trusted_comment(&v("0.2.0"), Platform::WindowsX64, &name),
    );
    let json = rig.publish("v0.2.0", false, &[(&name, data, sig)]);
    let (msg, _) = download_rejected(&rig, &json);
    assert!(msg.contains("does not match"), "{msg}");
}

#[test]
fn a_wrong_trusted_comment_is_rejected() {
    let name = windows_name();
    for (comment, expect) in [
        // An old, validly signed installer replayed as 0.2.0.
        (
            format!("rusty-darts 0.1.0 windows-x86_64 {name}"),
            "version 0.1.0, not 0.2.0",
        ),
        (
            format!("rusty-darts 0.2.0 linux-x86_64 {name}"),
            "linux-x86_64, not windows-x86_64",
        ),
        (
            "rusty-darts 0.2.0 windows-x86_64 other.exe".to_owned(),
            "\"other.exe\"",
        ),
        (
            format!("timestamp:1\tfile:{name}"),
            "not in the expected format",
        ),
        (
            format!("other-app 0.2.0 windows-x86_64 {name}"),
            "not in the expected format",
        ),
    ] {
        let rig = Rig::new();
        let data = installer_bytes();
        let sig = rig.key.sign(&data, &comment);
        let json = rig.publish("v0.2.0", false, &[(&name, data, sig)]);
        let (msg, exists) = download_rejected(&rig, &json);
        assert!(msg.contains(expect), "{comment}: {msg}");
        assert!(!exists);
    }
}

#[test]
fn a_damaged_signature_file_is_rejected() {
    let rig = Rig::new();
    let json = rig.publish(
        "v0.2.0",
        false,
        &[(&windows_name(), installer_bytes(), "not a signature".into())],
    );
    let (msg, _) = download_rejected(&rig, &json);
    assert!(msg.contains("damaged"), "{msg}");
}

#[test]
fn an_interrupted_download_resumes() {
    let rig = Rig::new();
    let (json, data) = rig.windows_release("0.2.0");
    rig.latest(&json);
    let path = format!("/dl/v0.2.0/{}", windows_name());
    rig.server.cut(&path, 150_000);
    let u = rig.updater(rig.windows_config("0.1.0"));
    u.check_blocking(false);
    let msg = failed(&u.download_blocking()).to_owned();
    assert!(msg.contains("could not be downloaded"), "{msg}");
    let part = rig.dir.join(format!("downloads/{}.part", windows_name()));
    assert_eq!(fs::metadata(&part).unwrap().len(), 150_000);

    assert!(matches!(u.download_blocking(), Status::ReadyToInstall(_)));
    let log = rig.server.log();
    assert!(log.contains(&format!("{path} bytes=150000-")), "{log:?}");
    assert_eq!(
        fs::read(rig.dir.join(format!("downloads/{}", windows_name()))).unwrap(),
        data
    );
}

#[test]
fn without_a_signing_key_nothing_is_installed() {
    let rig = Rig::new();
    rig.latest(&rig.windows_release("0.2.0").0);
    let mut config = rig.windows_config("0.1.0");
    config.public_key = None;
    let u = rig.updater(config);
    let s = u.check_blocking(false);
    let r = available(&s);
    assert!(
        r.install_blocked
            .as_deref()
            .unwrap()
            .contains("no update signing key")
    );
    assert!(failed(&u.download_blocking()).contains("no update signing key"));
    assert!(
        !rig.server.log().iter().any(|l| l.starts_with("/dl/")),
        "nothing downloaded"
    );
    // The real constant is still the placeholder until the maintainer
    // replaces it (RELEASING.md). When they do, this test reminds them
    // that the key must parse.
    if PUBLIC_KEY.starts_with("REPLACE") {
        assert!(signature::parse_public_key(PUBLIC_KEY).is_none());
    } else {
        assert!(signature::parse_public_key(PUBLIC_KEY).is_some());
    }
}

#[test]
fn a_notice_only_copy_offers_the_link() {
    let rig = Rig::new();
    rig.latest(&rig.windows_release("0.2.0").0);
    let config = rig.config(
        "0.1.0",
        Platform::WindowsX64,
        Mode::NoticeOnly("This is a development build.".into()),
    );
    let u = rig.updater(config);
    let s = u.check_blocking(false);
    assert_eq!(
        available(&s).install_blocked.as_deref(),
        Some("This is a development build.")
    );
    assert!(failed(&u.download_blocking()).contains("development build"));
}

#[test]
fn a_release_without_this_platform_offers_the_link() {
    let rig = Rig::new();
    let json = rig.publish("v0.2.0", false, &[]);
    rig.latest(&json);
    let u = rig.updater(rig.windows_config("0.1.0"));
    let s = u.check_blocking(false);
    assert!(
        available(&s)
            .install_blocked
            .as_deref()
            .unwrap()
            .contains("no signed file")
    );
}

#[test]
fn trusted_comment_format() {
    assert_eq!(
        signature::trusted_comment(
            &v("0.2.0"),
            Platform::WindowsX64,
            "rusty-darts-0.2.0-windows-x86_64-setup.exe"
        ),
        "rusty-darts 0.2.0 windows-x86_64 rusty-darts-0.2.0-windows-x86_64-setup.exe"
    );
    let ver = v("1.0.0-rc.1");
    let e = signature::Expected {
        version: &ver,
        platform: Platform::LinuxX64,
        file_name: "f.tar.gz",
    };
    assert!(signature::check_comment("rusty-darts 1.0.0-rc.1 linux-x86_64 f.tar.gz", &e).is_ok());
    assert!(
        signature::check_comment("rusty-darts 1.0.0-rc.1 linux-x86_64 f.tar.gz x", &e).is_err()
    );
    assert!(signature::check_comment("rusty-darts  1.0.0-rc.1 linux-x86_64 f.tar.gz", &e).is_err());
}

// ---- Windows command line ----

#[test]
fn installer_command_line() {
    let args = install::installer_args(false, Path::new("C:/Temp/x/setup.log"));
    let args: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        [
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/CLOSEAPPLICATIONS",
            "/NOCANCEL",
            "/AUTOUPDATE=1",
            "/CURRENTUSER",
            "/LOG=C:/Temp/x/setup.log",
        ]
    );
    let all = install::installer_args(true, Path::new("l"));
    assert!(all.iter().any(|a| a == "/ALLUSERS"));
    assert!(!all.iter().any(|a| a == "/CURRENTUSER"));
}

#[test]
fn the_inno_script_relaunches_only_after_an_automatic_update() {
    let iss = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/windows/rusty-darts.iss"),
    )
    .unwrap();
    assert!(iss.contains("AppId={{82324E7E-C3F2-41E1-ACCC-45820D11B415}"));
    assert!(iss.contains("Check: IsAutoUpdate"));
    assert!(iss.contains("{param:AUTOUPDATE|0}"));
    assert!(
        iss.contains("postinstall skipifsilent"),
        "the interactive checkbox stays"
    );
    assert!(iss.contains("PrivilegesRequiredOverridesAllowed=dialog commandline"));
}

// ---- Install detection ----

fn release_folder(base: &Path, version: &str, platform: Platform) -> PathBuf {
    let dir = base.join(format!("rusty-darts-{version}-{}", platform.token()));
    fs::create_dir_all(dir.join("resources")).unwrap();
    fs::write(dir.join(platform.exe_name()), b"exe").unwrap();
    fs::write(
        dir.join("resources").join(install::RELEASE_MARKER),
        format!("{}\n", install::marker_line(&v(version), platform)),
    )
    .unwrap();
    dir
}

#[test]
fn detects_how_the_app_was_installed() {
    let base = scratch();
    let cur = v("0.1.0");

    // cargo run: no marker.
    let dev = base.join("target/debug");
    fs::create_dir_all(&dev).unwrap();
    assert!(matches!(
        install::detect(Some(&dev), &cur, Some(Platform::LinuxX64)),
        Mode::NoticeOnly(m) if m.contains("development build")
    ));

    let linux = release_folder(&base, "0.1.0", Platform::LinuxX64);
    assert_eq!(
        install::detect(Some(&linux), &cur, Some(Platform::LinuxX64)),
        Mode::LinuxFolder { dir: linux.clone() }
    );
    assert!(matches!(
        install::detect(Some(&linux), &v("0.1.1"), Some(Platform::LinuxX64)),
        Mode::NoticeOnly(m) if m.contains("does not match")
    ));

    let win = release_folder(&base, "0.1.0", Platform::WindowsX64);
    assert!(matches!(
        install::detect(Some(&win), &cur, Some(Platform::WindowsX64)),
        Mode::NoticeOnly(m) if m.contains("portable")
    ));
    fs::write(win.join(install::INNO_UNINSTALLER), b"").unwrap();
    assert_eq!(
        install::detect(Some(&win), &cur, Some(Platform::WindowsX64)),
        Mode::WindowsInstaller {
            app_dir: win.clone(),
            all_users: false
        }
    );
    assert!(matches!(
        install::detect(Some(&win), &cur, None),
        Mode::NoticeOnly(_)
    ));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&linux, fs::Permissions::from_mode(0o555)).unwrap();
        // Root can write anyway; only check where permissions apply.
        if !install::is_writable(&linux) {
            assert!(matches!(
                install::detect(Some(&linux), &cur, Some(Platform::LinuxX64)),
                Mode::NoticeOnly(m) if m.contains("cannot write")
            ));
        }
        fs::set_permissions(&linux, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn this_test_binary_is_a_development_build() {
    let config = Config::for_this_app();
    assert!(
        matches!(config.mode, Mode::NoticeOnly(_)),
        "{:?}",
        config.mode
    );
    assert!(config.https_only);
    assert_eq!(
        config.api_base,
        "https://api.github.com/repos/thevidko/rusty-darts"
    );
}

// ---- Linux: unpack, swap, roll back ----

/// A release tarball like `xtask dist --archive` makes.
fn tarball(version: &str, extra: impl FnOnce(&mut tar::Builder<Vec<u8>>)) -> Vec<u8> {
    let top = format!("rusty-darts-{version}-linux-x86_64");
    let mut b = tar::Builder::new(Vec::new());
    let mut add = |path: &str, data: &[u8], mode: u32| {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(mode);
        h.set_entry_type(tar::EntryType::Regular);
        b.append_data(&mut h, format!("{top}/{path}"), data)
            .unwrap();
    };
    add("rusty-darts", format!("new {version}").as_bytes(), 0o755);
    add(
        "resources/RELEASE",
        format!("rusty-darts {version} linux-x86_64\n").as_bytes(),
        0o644,
    );
    add("resources/voices/a/pack.toml", b"name = 'a'", 0o644);
    extra(&mut b);
    let tar = b.into_inner().unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&tar).unwrap();
    gz.finish().unwrap()
}

#[test]
fn linux_update_swaps_the_folder() {
    let rig = Rig::new();
    let install_dir = release_folder(&rig.dir.join("opt"), "0.1.0", Platform::LinuxX64);
    fs::write(install_dir.join("old-only.txt"), b"x").unwrap();
    let data = tarball("0.2.0", |_| {});
    let name = release::asset_name(&v("0.2.0"), Platform::LinuxX64);
    let sig = rig.key.sign(
        &data,
        &signature::trusted_comment(&v("0.2.0"), Platform::LinuxX64, &name),
    );
    rig.latest(&rig.publish("v0.2.0", false, &[(&name, data, sig)]));
    let config = rig.config(
        "0.1.0",
        Platform::LinuxX64,
        Mode::LinuxFolder {
            dir: install_dir.clone(),
        },
    );
    let u = rig.updater(config);
    assert!(available(&u.check_blocking(false)).can_install());
    let s = u.download_blocking();
    assert!(matches!(s, Status::ReadyToInstall(_)), "{s:?}");
    assert_eq!(
        fs::read(install_dir.join("rusty-darts")).unwrap(),
        b"exe",
        "nothing replaced before install()"
    );

    let after = u.install().unwrap();
    assert_eq!(
        after,
        AfterInstall::Restart(install_dir.join("rusty-darts"))
    );
    assert_eq!(
        fs::read(install_dir.join("rusty-darts")).unwrap(),
        b"new 0.2.0"
    );
    assert!(install_dir.join("resources/voices/a/pack.toml").is_file());
    assert!(!install_dir.join("old-only.txt").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(install_dir.join("rusty-darts"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111, "still executable");
    }
    let old = install::old_dir(&install_dir);
    assert!(
        old.join("old-only.txt").is_file(),
        "the previous version is kept until the next start"
    );
    assert!(!install::staging_dir(&install_dir).unwrap().exists());

    // Next start: the leftovers go, a newer partial download stays.
    let downloads = rig.dir.join("downloads");
    fs::write(
        downloads.join("rusty-darts-0.3.0-linux-x86_64.tar.gz.part"),
        b"p",
    )
    .unwrap();
    fs::write(
        downloads.join("rusty-darts-0.2.0-linux-x86_64.tar.gz.minisig"),
        b"s",
    )
    .unwrap();
    install::cleanup(Some(&install_dir), &downloads, &v("0.2.0"));
    assert!(!old.exists());

    // Folders without a release marker are never deleted.
    let plain = rig.dir.join("usr/bin");
    let plain_old = rig.dir.join("usr/bin.old");
    fs::create_dir_all(&plain).unwrap();
    fs::create_dir_all(plain_old.join("keep")).unwrap();
    install::cleanup(Some(&plain), &downloads, &v("0.2.0"));
    assert!(plain_old.join("keep").is_dir());
    let junk_old = install::old_dir(&install_dir);
    fs::create_dir_all(junk_old.join("not-ours")).unwrap();
    install::cleanup(Some(&install_dir), &downloads, &v("0.2.0"));
    assert!(junk_old.join("not-ours").is_dir(), "no marker in .old");
    assert!(
        downloads
            .join("rusty-darts-0.3.0-linux-x86_64.tar.gz.part")
            .exists()
    );
    assert!(
        !downloads
            .join("rusty-darts-0.2.0-linux-x86_64.tar.gz.minisig")
            .exists()
    );
}

#[test]
fn a_failed_swap_rolls_back() {
    let base = scratch();
    let install_dir = release_folder(&base, "0.1.0", Platform::LinuxX64);
    let missing = base.join("staging-that-does-not-exist");
    let err = install::swap_in(&missing, &install_dir).unwrap_err();
    assert!(err.contains("current version was kept"), "{err}");
    assert_eq!(fs::read(install_dir.join("rusty-darts")).unwrap(), b"exe");
    assert!(!install::old_dir(&install_dir).exists());

    // Something else called <dir>.old is never deleted.
    let old = install::old_dir(&install_dir);
    fs::create_dir_all(old.join("junk")).unwrap();
    let staged = release_folder(&base.join("s"), "0.2.0", Platform::LinuxX64);
    let err = install::swap_in(&staged, &install_dir).unwrap_err();
    assert!(err.contains("not an earlier Rusty Darts"), "{err}");
    assert!(old.join("junk").is_dir());

    // A leftover .old from an interrupted update is replaced.
    fs::remove_dir_all(&old).unwrap();
    let leftover = release_folder(&base.join("l"), "0.0.9", Platform::LinuxX64);
    fs::rename(&leftover, &old).unwrap();
    install::swap_in(&staged, &install_dir).unwrap();
    assert!(
        fs::read_to_string(install_dir.join("resources/RELEASE"))
            .unwrap()
            .contains("0.2.0")
    );
    assert!(
        fs::read_to_string(old.join("resources/RELEASE"))
            .unwrap()
            .contains("0.1.0"),
        "the previous version replaced the leftover"
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn unsafe_tarballs_are_refused() {
    let base = scratch();
    let ver = v("0.2.0");
    let top = "rusty-darts-0.2.0-linux-x86_64";
    let check = |data: Vec<u8>| {
        let archive = base.join("a.tar.gz");
        fs::write(&archive, data).unwrap();
        install::unpack_tarball(&archive, &base.join("st"), top, &ver, Platform::LinuxX64)
    };
    assert!(check(tarball("0.2.0", |_| {})).is_ok());

    let symlink = tarball("0.2.0", |b| {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        b.append_link(&mut h, format!("{top}/evil"), "/etc/passwd")
            .unwrap();
    });
    assert!(check(symlink).unwrap_err().contains("not a plain file"));

    let outside = tarball("0.2.0", |b| {
        let mut h = tar::Header::new_gnu();
        h.set_size(1);
        b.append_data(&mut h, "elsewhere/x", &b"x"[..]).unwrap();
    });
    assert!(check(outside).unwrap_err().contains("outside"));

    // "../" cannot be written with append_data (tar refuses), so write the
    // name into the header by hand.
    let dotdot = tarball("0.2.0", |b| {
        let mut h = tar::Header::new_gnu();
        h.as_old_mut().name[..9].copy_from_slice(b"../escape");
        h.set_size(1);
        h.set_entry_type(tar::EntryType::Regular);
        h.set_cksum();
        b.append(&h, &b"x"[..]).unwrap();
    });
    assert!(check(dotdot).unwrap_err().contains("unsafe path"));
    assert!(!base.join("escape").exists());

    // The marker must name the expected version.
    let archive = base.join("b.tar.gz");
    fs::write(&archive, tarball("0.2.0", |_| {})).unwrap();
    assert!(
        install::unpack_tarball(
            &archive,
            &base.join("st"),
            top,
            &v("0.2.1"),
            Platform::LinuxX64
        )
        .unwrap_err()
        .contains("another version")
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn choosing_ignores_drafts_and_bad_tags() {
    let r = |tag: &str, draft: bool| release::ApiRelease {
        tag_name: tag.into(),
        html_url: String::new(),
        body: None,
        draft,
        prerelease: false,
        assets: vec![],
    };
    let list = [
        r("nightly", false),
        r("v0.5.0", true),
        r("0.3.0", false),
        r("v0.2.0", false),
    ];
    let (ver, _) = release::choose(&v("0.1.0"), &list).unwrap();
    assert_eq!(ver, v("0.3.0"));
    assert!(release::choose(&v("0.3.0"), &list).is_none());
}

// ---- Signatures made by a real signer (rsign2), see fixtures/README.md ----

#[test]
fn signatures_from_a_real_signer_verify() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/fixtures");
    let name = "rusty-darts-0.2.0-linux-x86_64.tar.gz";
    let file = fixtures.join(name);
    let ver = v("0.2.0");
    let expected = signature::Expected {
        version: &ver,
        platform: Platform::LinuxX64,
        file_name: name,
    };
    let scratch = scratch();
    let tampered = scratch.join(name);
    let mut data = fs::read(&file).unwrap();
    data[0] ^= 1;
    fs::write(&tampered, data).unwrap();
    for kind in ["ed25519", "slh-dsa"] {
        let public = fs::read_to_string(fixtures.join(format!("{kind}.pub"))).unwrap();
        let key = signature::parse_public_key(public.lines().nth(1).unwrap()).unwrap();
        let sig = fs::read_to_string(fixtures.join(format!("{name}.{kind}.minisig"))).unwrap();
        signature::verify_file(&key, &file, &sig, &expected)
            .unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(
            signature::verify_file(&key, &tampered, &sig, &expected),
            Err(signature::VerifyError::InvalidSignature),
            "{kind}"
        );
        let other = v("0.2.1");
        let wrong = signature::Expected {
            version: &other,
            ..expected.clone()
        };
        assert!(matches!(
            signature::verify_file(&key, &file, &sig, &wrong),
            Err(signature::VerifyError::WrongVersion { .. })
        ));
    }
    // A signature made by one key type is refused by the other key.
    let ed = fs::read_to_string(fixtures.join("ed25519.pub")).unwrap();
    let ed = signature::parse_public_key(ed.lines().nth(1).unwrap()).unwrap();
    let pq_sig = fs::read_to_string(fixtures.join(format!("{name}.slh-dsa.minisig"))).unwrap();
    assert!(signature::verify_file(&ed, &file, &pq_sig, &expected).is_err());
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn the_embedded_public_key_is_the_maintainers_real_key() {
    assert!(signature::parse_public_key(PUBLIC_KEY).is_some());
    // minisign stores the key id little-endian after the 2-byte algorithm.
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut raw = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in PUBLIC_KEY.bytes().take_while(|&c| c != b'=') {
        acc = (acc << 6) | ALPHABET.iter().position(|&a| a == c).unwrap() as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            raw.push((acc >> bits) as u8);
        }
    }
    let mut id = raw[2..10].to_vec();
    id.reverse();
    let hex: String = id.iter().map(|b| format!("{b:02X}")).collect();
    assert_eq!(hex, "B7C8EB74A9005EBD");
}
