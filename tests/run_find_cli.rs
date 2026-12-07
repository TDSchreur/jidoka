//! `jidoka run find --pr <url>`: the unfinished run that recorded a pull request, read from a fake dashboard.
#![cfg(debug_assertions)]
#![allow(
    clippy::unwrap_used,
    reason = "integration test helpers fail the test by panicking"
)]

mod common;

const RUNS: &str = r#"[
{"id":"1","title":"Old run","gates":[],"project":"p","stage":"finish","status":"done","pr":"https://github.com/owner/repo/pull/12"},
{"id":"2","title":"Other pull request","gates":[],"project":"p","stage":"finish","status":"running","pr":"https://github.com/owner/repo/pull/1"},
{"id":"3","title":"Add CSV export","gates":[],"project":"p","stage":"finish","status":"running","pr":"https://github.com/owner/repo/pull/12"},
{"id":"4","title":"Azure change","gates":[],"project":"p","stage":"finish","status":"blocked","pr":"https://dev.azure.com/org/My%20Project/_git/repo/pullrequest/7"},
{"id":"5","title":"Done on Azure","gates":[],"project":"p","stage":"finish","status":"done","pr":"https://dev.azure.com/org/p/_git/repo/pullrequest/9"}
]"#;

/// Runs `jidoka run find` with `args` against a fake dashboard that serves `RUNS` once.
fn find(args: &[&str]) -> std::process::Output {
    use std::io::{Read, Write};
    let data = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut chunk = [0u8; 1024];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            let read = stream.read(&mut chunk).unwrap();
            assert!(read > 0, "the client closed before sending a request");
            request.extend_from_slice(&chunk[..read]);
        }
        assert!(request.starts_with(b"GET /api/runs "), "unexpected request");
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{RUNS}",
            RUNS.len()
        )
        .unwrap();
    });
    let output = common::jidoka_in(data.path())
        .args(["run", "find"])
        .args(args)
        .env("JIDOKA_TEST_ADDRESS", &address)
        .output()
        .unwrap();
    // When the CLI fails before connecting, the server would wait in `accept` forever.
    if output.status.success() {
        server.join().unwrap();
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
