//! Downloads against a tiny HTTP server on 127.0.0.1. No internet.

use super::*;
use std::io::{BufRead, Cursor};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;
use zip::write::SimpleFileOptions;

/// How the test server behaves.
#[derive(Default)]
struct Behaviour {
    body: Vec<u8>,
    /// Close the connection after this many body bytes, once.
    cut_after: Option<usize>,
    /// Answer 200 with the whole body even when a Range is asked for.
    ignore_range: bool,
    /// Send the body slowly (1 KiB every 5 ms).
    slow: bool,
    /// Answer every request with this status and no body.
    status: Option<u16>,
}

struct Server {
    url: String,
    /// The Range header of each request ("" for none).
    ranges: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start(behaviour: Behaviour) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.zip", listener.local_addr().unwrap());
        let behaviour = Arc::new(Mutex::new(behaviour));
        let ranges = Arc::new(Mutex::new(Vec::new()));
        let (b, r) = (behaviour.clone(), ranges.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (b, r) = (b.clone(), r.clone());
                std::thread::spawn(move || {
                    let _ = serve(stream, &b, &r);
                });
            }
        });
        Server { url, ranges }
    }

    fn ranges(&self) -> Vec<String> {
        self.ranges.lock().unwrap().clone()
    }
}

fn serve(
    mut stream: TcpStream,
    behaviour: &Mutex<Behaviour>,
    ranges: &Mutex<Vec<String>>,
) -> io::Result<()> {
    let mut reader = io::BufReader::new(stream.try_clone()?);
    let mut range = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range:") {
            range = v.trim().to_string();
        }
    }
    ranges.lock().unwrap().push(range.clone());
    let (status, body, cut, slow) = {
        let mut b = behaviour.lock().unwrap();
        (b.status, b.body.clone(), b.cut_after.take(), b.slow)
    };
    if let Some(status) = status {
        write!(
            stream,
            "HTTP/1.1 {status} Nope\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?;
        return Ok(());
    }
    let ignore_range = behaviour.lock().unwrap().ignore_range;
    let start: usize = range
        .strip_prefix("bytes=")
        .and_then(|r| r.strip_suffix('-'))
        .and_then(|n| n.parse().ok())
        .filter(|_| !ignore_range)
        .unwrap_or(0);
    if start > body.len() {
        write!(
            stream,
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?;
        return Ok(());
    }
    let part = &body[start..];
    if start > 0 {
        write!(
            stream,
            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{}\r\nConnection: close\r\n\r\n",
            part.len(),
            body.len() - 1,
            body.len()
        )?;
    } else {
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            part.len()
        )?;
    }
    let send = cut.map_or(part.len(), |c| c.min(part.len()));
    if slow {
        for chunk in part[..send].chunks(1024) {
            stream.write_all(chunk)?;
            std::thread::sleep(Duration::from_millis(5));
        }
    } else {
        stream.write_all(&part[..send])?;
    }
    stream.flush()?;
    // Dropping the stream closes the connection, early if cut.
    Ok(())
}

fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in entries {
        w.start_file(*name, stored).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// A model-like zip of about 600 KB (stored, so cuts land mid-file).
fn model_zip() -> Vec<u8> {
    let big: Vec<u8> = (0..600_000u32).map(|i| (i % 251) as u8).collect();
    make_zip(&[
        ("model/am/final.mdl", &big),
        ("model/conf/model.conf", b"--x=1\n"),
    ])
}

fn sha(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch() -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let d = std::env::temp_dir().join(format!("darts-download-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn job(server: &Server, data: &[u8], dir: &Path) -> Job {
    Job {
        id: "test-model".into(),
        url: server.url.clone(),
        sha256: sha(data),
        size: Some(data.len() as u64),
        root: "model".into(),
        check_file: "am/final.mdl".into(),
        downloads_dir: dir.join("downloads"),
        install_dir: dir.join("models"),
    }
}

fn run_sync(job: &Job) -> (Result<PathBuf, Error>, Vec<Event>) {
    let mut events = Vec::new();
    let r = run(job, &AtomicBool::new(false), &mut |e| events.push(e));
    (r, events)
}

#[test]
fn downloads_verifies_and_installs() {
    let data = model_zip();
    let server = Server::start(Behaviour {
        body: data.clone(),
        ..Behaviour::default()
    });
    let dir = scratch();
    let job = job(&server, &data, &dir);
    assert!(!job.is_installed());
    let (r, events) = run_sync(&job);
    let installed = r.unwrap();
    assert_eq!(installed, dir.join("models/model"));
    assert!(job.is_installed());
    assert_eq!(
        fs::read_to_string(installed.join("conf/model.conf")).unwrap(),
        "--x=1\n"
    );
    assert!(events.contains(&Event::Verifying));
    assert!(events.contains(&Event::Unpacking));
    assert!(events.contains(&Event::Progress {
        done: data.len() as u64,
        total: Some(data.len() as u64)
    }));
    assert_eq!(job.partial_bytes(), None, "no part left");
    assert!(
        !dir.join("downloads/test-model.zip").exists(),
        "zip removed"
    );
    assert!(!dir.join("models/.unpack-test-model").exists());
    assert_eq!(server.ranges(), [""]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn resumes_after_a_cut() {
    let data = model_zip();
    let server = Server::start(Behaviour {
        body: data.clone(),
        cut_after: Some(250_000),
        ..Behaviour::default()
    });
    let dir = scratch();
    let job = job(&server, &data, &dir);

    let (r, _) = run_sync(&job);
    match r {
        Err(Error::Interrupted { done, total, .. }) => {
            assert_eq!(done, 250_000);
            assert_eq!(total, Some(data.len() as u64));
        }
        other => panic!("expected an interruption, got {other:?}"),
    }
    assert_eq!(job.partial_bytes(), Some(250_000), "part kept for resume");
    assert!(!job.is_installed());

    let (r, events) = run_sync(&job);
    r.unwrap();
    assert!(job.is_installed());
    assert_eq!(server.ranges(), ["", "bytes=250000-"]);
    assert_eq!(
        events.first(),
        Some(&Event::Progress {
            done: 250_000,
            total: Some(data.len() as u64)
        }),
        "progress starts where the part ended"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn restarts_when_the_server_ignores_range() {
    let data = model_zip();
    let server = Server::start(Behaviour {
        body: data.clone(),
        cut_after: Some(100_000),
        ignore_range: true,
        ..Behaviour::default()
    });
    let dir = scratch();
    let job = job(&server, &data, &dir);
    assert!(run_sync(&job).0.is_err());
    run_sync(&job).0.unwrap();
    assert!(job.is_installed());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_part_larger_than_the_file_starts_over() {
    let data = model_zip();
    let server = Server::start(Behaviour {
        body: data.clone(),
        ..Behaviour::default()
    });
    let dir = scratch();
    let mut job = job(&server, &data, &dir);
    // Size unknown, so the oversized part is only detected by the 416.
    job.size = None;
    fs::create_dir_all(&job.downloads_dir).unwrap();
    fs::write(job.part_path(), vec![0u8; data.len() + 10]).unwrap();
    run_sync(&job).0.unwrap();
    assert_eq!(
        server.ranges(),
        [format!("bytes={}-", data.len() + 10), String::new()]
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn bad_hash_is_rejected_and_deleted() {
    let data = model_zip();
    let server = Server::start(Behaviour {
        body: data.clone(),
        ..Behaviour::default()
    });
    let dir = scratch();
    let mut job = job(&server, &data, &dir);
    job.sha256 = "0".repeat(64);
    let (r, _) = run_sync(&job);
    match r {
        Err(Error::HashMismatch { expected, got }) => {
            assert_eq!(expected, "0".repeat(64));
            assert_eq!(got, sha(&data));
        }
        other => panic!("expected a hash mismatch, got {other:?}"),
    }
    assert_eq!(job.partial_bytes(), None, "the bad file is deleted");
    assert!(!dir.join("downloads/test-model.zip").exists());
    assert!(!job.target().exists(), "nothing installed");
    let msg = Error::HashMismatch {
        expected: "a".into(),
        got: "b".into(),
    }
    .to_string();
    assert!(msg.contains("deleted"), "{msg}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn zip_slip_is_rejected() {
    for evil in [
        "../evil.txt",
        "model/../../evil.txt",
        "/tmp/evil.txt",
        "other/x",
    ] {
        let data = make_zip(&[("model/am/final.mdl", b"ok"), (evil, b"bad")]);
        let server = Server::start(Behaviour {
            body: data.clone(),
            ..Behaviour::default()
        });
        let dir = scratch();
        let job = job(&server, &data, &dir);
        let (r, _) = run_sync(&job);
        assert!(
            matches!(r, Err(Error::BadArchive(_))),
            "{evil} accepted: {r:?}"
        );
        assert!(!job.target().exists(), "{evil}: nothing installed");
        assert!(!dir.join("models/.unpack-test-model").exists());
        assert!(!dir.join("evil.txt").exists());
        assert!(!dir.join("models/evil.txt").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn missing_check_file_is_rejected() {
    let data = make_zip(&[("model/readme.txt", b"no model here")]);
    let server = Server::start(Behaviour {
        body: data.clone(),
        ..Behaviour::default()
    });
    let dir = scratch();
    let job = job(&server, &data, &dir);
    assert!(matches!(run_sync(&job).0, Err(Error::BadArchive(_))));
    assert!(!job.target().exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reinstall_replaces_the_old_folder() {
    let data = model_zip();
    let server = Server::start(Behaviour {
        body: data.clone(),
        ..Behaviour::default()
    });
    let dir = scratch();
    let job = job(&server, &data, &dir);
    fs::create_dir_all(job.target().join("am")).unwrap();
    fs::write(job.target().join("stale.txt"), b"old").unwrap();
    run_sync(&job).0.unwrap();
    assert!(job.is_installed());
    assert!(!job.target().join("stale.txt").exists());
    assert!(!dir.join("models/.old-test-model").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cancel_stops_and_deletes_the_part() {
    let data = model_zip();
    let server = Server::start(Behaviour {
        body: data.clone(),
        slow: true,
        ..Behaviour::default()
    });
    let dir = scratch();
    let job = job(&server, &data, &dir);
    let (tx, rx) = mpsc::channel();
    let handle = spawn(job.clone(), move |e| {
        let _ = tx.send(e);
    });
    // Wait until bytes are flowing, then cancel.
    loop {
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Event::Progress { done, .. } if done > 0 => break,
            Event::Progress { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    handle.cancel();
    let last = loop {
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Event::Progress { .. } => {}
            other => break other,
        }
    };
    assert_eq!(last, Event::Cancelled);
    handle.join();
    assert_eq!(job.partial_bytes(), None);
    assert!(!job.target().exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn http_errors_and_unreachable_servers_are_reported() {
    let data = model_zip();
    let server = Server::start(Behaviour {
        status: Some(404),
        ..Behaviour::default()
    });
    let dir = scratch();
    let job = job(&server, &data, &dir);
    match run_sync(&job).0 {
        Err(Error::Http { status: 404, url }) => assert_eq!(url, server.url),
        other => panic!("expected HTTP 404, got {other:?}"),
    }

    // A port nobody listens on.
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let mut job = job.clone();
    job.url = format!("http://127.0.0.1:{port}/x.zip");
    let err = run_sync(&job).0.unwrap_err();
    assert!(matches!(err, Error::Network(_)), "{err:?}");
    assert!(err.to_string().contains("internet connection"), "{err}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn interrupted_message_is_readable() {
    let e = Error::Interrupted {
        done: 41_205_931 / 2,
        total: Some(41_205_931),
        message: "reset".into(),
    };
    assert_eq!(
        e.to_string(),
        "the download stopped after 20.6 MB of 41.2 MB (reset). Start it again to resume."
    );
}

#[test]
fn a_plain_file_resumes_without_a_hash() {
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    let server = Server::start(Behaviour {
        body: data.clone(),
        cut_after: Some(120_000),
        ..Behaviour::default()
    });
    let dir = scratch();
    let file = FileDownload {
        url: server.url.clone(),
        dest: dir.join("tmp/setup.exe"),
        size: Some(data.len() as u64),
        sha256: None,
        https_only: false,
    };
    assert_eq!(file.part_path(), dir.join("tmp/setup.exe.part"));
    let cancel = AtomicBool::new(false);
    match download_file(&file, &cancel, &mut |_| {}) {
        Err(Error::Interrupted { done, .. }) => assert_eq!(done, 120_000),
        other => panic!("expected an interruption, got {other:?}"),
    }
    assert_eq!(fs::metadata(file.part_path()).unwrap().len(), 120_000);
    let got = download_file(&file, &cancel, &mut |_| {}).unwrap();
    assert_eq!(got, file.dest);
    assert_eq!(fs::read(&got).unwrap(), data);
    assert!(!file.part_path().exists());
    assert_eq!(server.ranges(), ["", "bytes=120000-"]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn https_only_refuses_plain_http() {
    let server = Server::start(Behaviour {
        body: b"x".to_vec(),
        ..Behaviour::default()
    });
    let dir = scratch();
    let file = FileDownload {
        url: server.url.clone(),
        dest: dir.join("f"),
        size: None,
        sha256: None,
        https_only: true,
    };
    let err = download_file(&file, &AtomicBool::new(false), &mut |_| {}).unwrap_err();
    assert!(
        matches!(&err, Error::Network(m) if m.to_lowercase().contains("https")),
        "{err:?}"
    );
    assert!(server.ranges().is_empty(), "no request was sent");
    fs::remove_dir_all(dir).unwrap();
}
