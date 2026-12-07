//! `jidoka run find --pr <url>`: the unfinished run that recorded a pull request, read from a fake dashboard.
#![cfg(debug_assertions)]
#![allow(
    clippy::unwrap_used,
    reason = "integration test helpers fail the test by panicking"
)]

mod common;

use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const RUNS: &str = r#"[
{"id":"1","title":"Old run","gates":[],"project":"p","stage":"finish","status":"done","pr":"https://github.com/owner/repo/pull/12"},
{"id":"2","title":"Other pull request","gates":[],"project":"p","stage":"finish","status":"running","pr":"https://github.com/owner/repo/pull/1"},
{"id":"3","title":"Add CSV export","gates":[],"project":"p","stage":"finish","status":"running","pr":"https://github.com/owner/repo/pull/12"},
{"id":"4","title":"Azure change","gates":[],"project":"p","stage":"finish","status":"blocked","pr":"https://dev.azure.com/org/My%20Project/_git/repo/pullrequest/7"},
{"id":"5","title":"Done on Azure","gates":[],"project":"p","stage":"finish","status":"done","pr":"https://dev.azure.com/org/p/_git/repo/pullrequest/9"}
]"#;

/// How long the fake dashboard waits for the CLI to connect, then for its whole request, and then for each write.
const WAIT: Duration = Duration::from_secs(30);
/// How often the fake dashboard checks whether it should stop while it waits.
const POLL: Duration = Duration::from_millis(10);

/// A fake dashboard that serves `RUNS` to one request. Dropping it stops the server and waits for it.
struct FakeDashboard {
    address: String,
    stop: Arc<AtomicBool>,
    server: Option<JoinHandle<Result<(), String>>>,
}

impl FakeDashboard {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let server = std::thread::spawn(move || serve(&listener, &stopped));
        Self {
            address,
            stop,
            server: Some(server),
        }
    }

    /// Stops the server and returns how serving the request went.
    fn finish(mut self) -> Result<(), String> {
        self.stop.store(true, Ordering::SeqCst);
        let server = self.server.take().unwrap();
        server
            .join()
            .unwrap_or_else(|_| Err("the fake dashboard panicked".into()))
    }
}

impl Drop for FakeDashboard {
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            self.stop.store(true, Ordering::SeqCst);
            let _ = server.join();
        }
    }
}

/// Answers one `GET /api/runs` with `RUNS`. Gives up when `stop` is set before the CLI has sent its request,
/// or when connecting, reading the whole request or writing takes longer than `WAIT`.
fn serve(listener: &TcpListener, stop: &AtomicBool) -> Result<(), String> {
    let deadline = Instant::now() + WAIT;
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if stop.load(Ordering::SeqCst) {
                    return Err("the CLI finished without connecting".into());
                }
                if Instant::now() >= deadline {
                    return Err(format!("the CLI did not connect within {WAIT:?}"));
                }
                std::thread::sleep(POLL);
            }
            Err(error) => return Err(format!("accepting the CLI's connection failed: {error}")),
        }
    };
    let failed = |error: std::io::Error| format!("talking to the CLI failed: {error}");
    stream.set_nonblocking(false).map_err(failed)?;
    stream.set_write_timeout(Some(WAIT)).map_err(failed)?;
    let deadline = Instant::now() + WAIT;
    let mut request = Vec::new();
    let mut chunk = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        if stop.load(Ordering::SeqCst) {
            return Err("the CLI finished without sending its whole request".into());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(format!("the CLI did not send its request within {WAIT:?}"));
        }
        // Each read waits at most the time left, and briefly, so `stop` is seen soon.
        stream
            .set_read_timeout(Some(remaining.min(POLL)))
            .map_err(failed)?;
        match stream.read(&mut chunk) {
            Ok(0) => return Err("the CLI closed the connection before sending a request".into()),
            Ok(read) => request.extend_from_slice(&chunk[..read]),
            // Unix reports a read timeout as `WouldBlock`, Windows as `TimedOut`.
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(error) => return Err(failed(error)),
        }
    }
    if !request.starts_with(b"GET /api/runs ") {
        return Err(format!(
            "unexpected request: {}",
            String::from_utf8_lossy(&request)
        ));
    }
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{RUNS}",
        RUNS.len()
    )
    .map_err(failed)
}

/// Runs `jidoka run find` with `args` against a fake dashboard that serves `RUNS` once.
fn find(args: &[&str]) -> std::process::Output {
    let data = tempfile::tempdir().unwrap();
    let dashboard = FakeDashboard::start();
    let output = common::jidoka_in(data.path())
        .args(["run", "find"])
        .args(args)
        .env("JIDOKA_TEST_ADDRESS", &dashboard.address)
        .output()
        .unwrap();
    let served = dashboard.finish();
    // A CLI that failed may not have connected at all; its output tells the test what went wrong.
    if output.status.success() {
        assert_eq!(served, Ok(()), "{output:?}");
    }
    output
}

fn json(output: &std::process::Output) -> serde_json::Value {
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn finds_the_unfinished_run_of_a_github_pull_request() {
    let url = "https://github.com/Owner/repo/pull/12/";
    let output = find(&["--pr", url]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "Run 3 owns this pull request: stage finish, status running\n  Add CSV export\n"
    );
    let found = json(&find(&["--pr", url, "--json"]));
    assert_eq!(
        found,
        serde_json::json!({"found": true, "id": "3", "title": "Add CSV export", "stage": "finish", "status": "running"})
    );
}

#[test]
fn finds_the_unfinished_run_of_an_azure_repos_pull_request() {
    let found = json(&find(&[
        "--json",
        "--pr",
        "https://dev.azure.com/org/My Project/_git/repo/pullrequest/7/",
    ]));
    assert_eq!(
        (&found["id"], &found["status"]),
        (&"4".into(), &"blocked".into())
    );
}

#[test]
fn reports_no_owner_without_failing() {
    let url = "https://github.com/owner/repo/pull/99";
    let output = find(&["--pr", url]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "No unfinished run recorded this pull request.\n"
    );
    assert_eq!(
        json(&find(&["--pr", url, "--json"])),
        serde_json::json!({"found": false})
    );
}

#[test]
fn ignores_done_runs() {
    let found = json(&find(&[
        "--pr",
        "https://dev.azure.com/org/p/_git/repo/pullrequest/9",
        "--json",
    ]));
    assert_eq!(found, serde_json::json!({"found": false}));
}
