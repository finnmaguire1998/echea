//! Fetches from a small server on this computer.
#![cfg(target_os = "macos")]

use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::Duration,
};

use fq_platform::download::{DownloadError, download};

fn local(url: &str) -> bool {
    url.starts_with("http://127.0.0.1:")
}

/// Answers one request with this, and then closes, or waits first if `hold`.
fn serve(answer: &'static [u8], hold: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}/pack.zip",
        listener.local_addr().unwrap().port()
    );
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]);
        let _ = stream.write_all(answer);
        let _ = stream.flush();
        if hold {
            thread::sleep(Duration::from_secs(30));
        }
    });
    url
}

fn place(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("fq-download-{}-{name}", std::process::id()));
    let _ = fs::remove_file(&path);
    path
}

fn fetch(url: &str, name: &str, cancel: bool) -> (Result<(), DownloadError>, Option<Vec<u8>>, u64) {
    let (to, progress) = (place(name), AtomicU64::new(0));
    let stop = AtomicBool::new(false);
    let result = thread::scope(|scope| {
        if cancel {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(500));
                stop.store(true, Ordering::Relaxed);
            });
        }
        download(url, &to, local, &progress, &stop)
    });
    let found = fs::read(&to).ok();
    let _ = fs::remove_file(to);
    (result, found, progress.load(Ordering::Relaxed))
}

#[test]
fn a_file_arrives_whole() {
    let url = serve(
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nsound",
        false,
    );
    let (result, found, _) = fetch(&url, "whole", false);
    assert_eq!(result, Ok(()));
    assert_eq!(found.as_deref(), Some(&b"sound"[..]));
}

#[test]
fn a_lost_connection_leaves_nothing() {
    let url = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 500\r\n\r\nsou", false);
    let (result, found, _) = fetch(&url, "lost", false);
    assert_eq!((result, found), (Err(DownloadError::Offline), None));
}

#[test]
fn a_missing_file_is_told_apart() {
    let url = serve(
        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        false,
    );
    let (result, found, _) = fetch(&url, "missing", false);
    assert_eq!((result, found), (Err(DownloadError::NotFound), None));
}

#[test]
fn it_can_be_cancelled_and_shows_how_far_it_got() {
    // Without a type, macOS holds back the first few bytes to guess one.
    let url = serve(
        b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 500\r\n\r\nsou",
        true,
    );
    let (result, found, progress) = fetch(&url, "cancel", true);
    assert_eq!((result, found), (Err(DownloadError::Cancelled), None));
    assert_eq!(progress, 3);
}

#[test]
fn only_allowed_addresses_are_asked_for() {
    let (result, _, _) = fetch("http://example.com/x", "refused", false);
    assert_eq!(result, Err(DownloadError::Refused));
}
