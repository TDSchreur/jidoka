use crate::{
    routing::ModelRouting,
    run::begin::{AgentSession, agent_homes},
    run::{AgentLiveness, LifecycleRequest, NewRun, Run, UpdateRun, parse_update},
    server::{CLI_TOKEN_HEADER, DashboardIdentity},
};
use std::{
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::Duration,
};

/// Creates a run on the Jidoka server at `server` and returns its id.
#[expect(
    clippy::too_many_arguments,
    reason = "seven inputs mirror the NewRun body fields; passing NewRun directly would collapse these"
)]
pub(crate) fn start_run(
    server: &str,
    token_file: &Path,
    title: &str,
    project: &str,
    repository: Option<String>,
    session: Option<&AgentSession>,
    model_routing: Option<ModelRouting>,
) -> Result<String, Box<dyn std::error::Error>> {
    let body = serde_json::to_vec(&NewRun {
        title: title.to_string(),
        project: project.to_string(),
        repository,
        session: session.map(|session| session.id.clone()),
        agent_homes: session
            .map(|session| agent_homes(std::slice::from_ref(session)))
            .unwrap_or_default(),
        model_routing,
    })?;
    let run: Run = serde_json::from_slice(&api_post(server, token_file, "/api/runs", &body)?)?;
    Ok(run.id)
}

/// The update for run `id`, or why the id or options are refused. Needs no server.
pub(crate) fn prepare_update(
    id: &str,
    options: &[&str],
) -> Result<UpdateRun, Box<dyn std::error::Error>> {
    check_run_id(id)?;
    Ok(parse_update(options)?)
}

/// Sends an already built update for run `id` to the Jidoka server at `server`.
///
/// Returns the server's notes on what it left out, such as a review comment that is already a Finding.
pub(crate) fn send_update(
    server: &str,
    token_file: &Path,
    id: &str,
    update: &UpdateRun,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    /// The part of the answer the CLI shows; the run itself is not needed.
    #[derive(serde::Deserialize)]
    struct Updated {
        #[serde(default)]
        notes: Vec<String>,
    }
    let answer = api_post(
        server,
        token_file,
        &format!("/api/runs/{id}"),
        &serde_json::to_vec(update)?,
    )?;
    Ok(serde_json::from_slice::<Updated>(&answer)?.notes)
}

/// What answers on a dashboard port.
#[derive(Debug, PartialEq)]
pub(crate) enum Probe {
    /// Nothing is listening.
    Absent,
    /// A Jidoka dashboard.
    Running(DashboardIdentity),
    /// Something else is using the port.
    Foreign,
}

/// The most a probe reads: far more than an info document, so a chatty listener cannot fill memory.
const PROBE_LIMIT: u64 = 4096;

/// How long a probe waits to connect: a local dashboard answers at once, so a slower listener is not ours.
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// How long one API call waits on a read or write: the dashboard answers locally, so this only catches a hung server.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// Advance can wait through the CI discovery grace and still needs time for host requests.
const ADVANCE_TIMEOUT: Duration = Duration::from_secs(180);

/// Asks the server at `server` (`host:port`) who it is, through `/api/info`, not the port alone.
/// Anything that does not answer as a Jidoka dashboard, including a listener that is slow or odd, is `Foreign`.
pub(crate) fn probe_dashboard(server: &str) -> io::Result<Probe> {
    let address = server
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid server address"))?;
    let mut stream = match TcpStream::connect_timeout(&address, PROBE_TIMEOUT) {
        Ok(stream) => stream,
        // Windows reports a closed port as a timeout, not a refusal. Nobody accepted, so nothing runs here;
        // binding the port later reports a real conflict.
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::TimedOut
            ) =>
        {
            return Ok(Probe::Absent);
        }
        Err(error) => return Err(error),
    };
    stream.set_read_timeout(Some(PROBE_TIMEOUT))?;
    stream.set_write_timeout(Some(PROBE_TIMEOUT))?;
    let sent = write!(
        stream,
        "GET /api/info HTTP/1.1\r\nHost: {server}\r\nConnection: close\r\n\r\n"
    );
    let mut response = Vec::new();
    // A read error keeps what arrived so far; an unfinished answer fails to parse and is foreign.
    let _ = stream.take(PROBE_LIMIT).read_to_end(&mut response);
    if sent.is_err() {
        return Ok(Probe::Foreign);
    }
    Ok(parse_info(&response).map_or(Probe::Foreign, Probe::Running))
}

fn parse_info(response: &[u8]) -> Option<DashboardIdentity> {
    let end = response.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    if !response.starts_with(b"HTTP/1.1 200 ") {
        return None;
    }
    serde_json::from_slice(&response[end..]).ok()
}

/// Refuses an id that is not a run number, before anything looks for a server.
pub(crate) fn check_run_id(id: &str) -> Result<(), &'static str> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Invalid run id");
    }
    Ok(())
}

/// Reads one run from the Jidoka server at `server`.
pub(crate) fn fetch_run(server: &str, id: &str) -> Result<Run, Box<dyn std::error::Error>> {
    check_run_id(id)?;
    Ok(serde_json::from_slice(&api_request(
        server,
        &format!("/api/runs/{id}"),
        None,
    )?)?)
}

/// A run as the dashboard serves it: the record, and whether that dashboard collects usage.
#[derive(serde::Deserialize)]
pub(crate) struct ServedRun {
    #[serde(flatten)]
    pub(crate) run: Run,
    /// A dashboard that does not say reads as not collecting, so it never makes a run look active.
    #[serde(default)]
    pub(crate) usage_collection: bool,
}

impl ServedRun {
    /// Whether an agent is working on the run, as of `now` (milliseconds since the Unix epoch).
    pub(crate) fn agent(&self, now: u64) -> AgentLiveness {
        self.run.agent_liveness(self.usage_collection, now)
    }
}

/// Reads run `id` from the running dashboard, with whether it collects usage.
pub(crate) fn get_served_run(id: &str) -> Result<ServedRun, Box<dyn std::error::Error>> {
    check_run_id(id)?;
    Ok(serde_json::from_slice(&api_request(
        &address()?,
        &format!("/api/runs/{id}"),
        None,
    )?)?)
}

/// Reads every run from the running dashboard, with whether it collects usage.
pub(crate) fn get_served_runs() -> Result<Vec<ServedRun>, Box<dyn std::error::Error>> {
    Ok(serde_json::from_slice(&api_request(
        &address()?,
        "/api/runs",
        None,
    )?)?)
}

/// Reads every run from the Jidoka server at `server`.
pub(crate) fn fetch_runs(server: &str) -> Result<Vec<Run>, Box<dyn std::error::Error>> {
    Ok(serde_json::from_slice(&api_request(
        server,
        "/api/runs",
        None,
    )?)?)
}

/// Reads every change group from the Jidoka server at `server`.
pub(crate) fn fetch_groups(
    server: &str,
) -> Result<Vec<crate::groups::Group>, Box<dyn std::error::Error>> {
    Ok(serde_json::from_slice(&api_request(
        server,
        "/api/groups",
        None,
    )?)?)
}

/// A bodiless GET of `route`, for the routes that have no typed reader.
pub(crate) fn api_get(server: &str, route: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    api_request(server, route, None)
}

pub(crate) fn api_post(
    server: &str,
    token_file: &Path,
    route: &str,
    body: &[u8],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    // Read on every call, so a restarted dashboard needs no manual step. The token is never put in an error.
    let token = crate::token::read_file(token_file)
        .ok_or("no CLI token for the Jidoka server; start or restart 'jidoka dashboard'")?;
    api_request(server, route, Some((&token, body)))
}

// Requests name the address they connect to in `Host`, which is the server's own authority.
// `post` is the CLI token and body of a POST; without it the request is a bodiless GET.
fn api_request(
    server: &str,
    route: &str,
    post: Option<(&str, &[u8])>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut stream = TcpStream::connect(server).map_err(|e| {
        io::Error::new(e.kind(), format!("cannot connect to the Jidoka server at {server}; start it with 'jidoka dashboard': {e}"))
    })?;
    let timeout = if route.ends_with("/advance") {
        ADVANCE_TIMEOUT
    } else {
        REQUEST_TIMEOUT
    };
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(REQUEST_TIMEOUT))?;
    match post {
        Some((cli_token, body)) => {
            write!(
                stream,
                "POST {route} HTTP/1.1\r\nHost: {server}\r\nContent-Type: application/json\r\n{CLI_TOKEN_HEADER}: {cli_token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )?;
            stream.write_all(body)?;
        }
        None => write!(
            stream,
            "GET {route} HTTP/1.1\r\nHost: {server}\r\nConnection: close\r\n\r\n"
        )?,
    }
    let mut response = Vec::new();
    stream.read_to_end(&mut response)?;
    let end = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("invalid server response")?
        + 4;
    let headers = std::str::from_utf8(&response[..end])?;
    if headers.starts_with("HTTP/1.1 401 ") {
        return Err("the Jidoka server rejected the CLI token; restart 'jidoka dashboard'".into());
    }
    if !headers.starts_with("HTTP/1.1 200 ") && !headers.starts_with("HTTP/1.1 201 ") {
        return Err(format!(
            "server rejected request: {}",
            String::from_utf8_lossy(&response[end..])
        )
        .into());
    }
    Ok(response[end..].to_vec())
}

/// The address of the dashboard the CLI talks to, the one `dashboard.json` points to.
///
/// Without one, the error says to start it. Debug builds honor `JIDOKA_TEST_ADDRESS`, so CLI tests can use a fake server on an OS-assigned port.
pub(crate) fn address() -> Result<String, String> {
    #[cfg(debug_assertions)]
    if let Ok(address) = std::env::var("JIDOKA_TEST_ADDRESS") {
        return Ok(address);
    }
    let runs = crate::server::runs_path().map_err(|error| error.to_string())?;
    crate::discovery::running(crate::server::data_dir(&runs))
        .map(|running| format!("{}:{}", crate::server::LOOPBACK_HOST, running.port))
        .ok_or_else(|| {
            "no Jidoka dashboard is running; start it with 'jidoka dashboard'".to_string()
        })
}

/// Where the dashboard writes the CLI token that POSTs must send.
pub(crate) fn token_file() -> io::Result<PathBuf> {
    Ok(crate::server::token_path(&crate::server::runs_path()?))
}

/// Where the plan of run `id` is saved, in the data dir; its folder is created.
pub(crate) fn plan_path(id: &str) -> io::Result<PathBuf> {
    crate::plans::plan_path_ready(&crate::server::runs_path()?, id)
}

/// The folder for the verification logs of run `id`: `logs/<run id>` in the data dir; nothing is created.
pub(crate) fn verification_logs_dir(id: &str) -> io::Result<PathBuf> {
    Ok(crate::server::data_dir(&crate::server::runs_path()?)
        .join("logs")
        .join(id))
}

/// POSTs `body` to `route` of the running dashboard, with the CLI token it wrote.
pub(crate) fn post(route: &str, body: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    api_post(&address()?, &token_file()?, route, body)
}

/// Reads run `id` from the running dashboard; a bad id is refused before the dashboard is looked for.
pub(crate) fn get_run(id: &str) -> Result<Run, Box<dyn std::error::Error>> {
    check_run_id(id)?;
    fetch_run(&address()?, id)
}

/// Reports a run update to the running dashboard.
///
/// A bad id or option is refused before the dashboard is looked for.
pub(crate) fn report(id: &str, options: &[&str]) -> Result<Vec<String>, String> {
    let update = prepare_update(id, options).map_err(|e| e.to_string())?;
    send_run_update(id, &update)
}

/// Sends an update that was already checked to the running dashboard.
pub(crate) fn send_run_update(id: &str, update: &UpdateRun) -> Result<Vec<String>, String> {
    let token_file = token_file().map_err(|e| e.to_string())?;
    send_update(&address()?, &token_file, id, update).map_err(|e| e.to_string())
}

/// Sends a lifecycle request for run `id` to the running dashboard.
pub(crate) fn send_lifecycle(id: &str, request: &LifecycleRequest) -> Result<(), String> {
    check_run_id(id).map_err(|error| error.to_string())?;
    let body = serde_json::to_vec(request).map_err(|error| error.to_string())?;
    post(&format!("/api/runs/{id}/lifecycle"), &body).map_err(|error| error.to_string())?;
    Ok(())
}

/// The change group that holds run `id`. A dashboard older than change groups cannot list them and fails here;
/// restart it with the updated CLI, as for any new API.
pub(crate) fn group_of_run(id: &str) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let groups = fetch_groups(&address()?)?;
    Ok(groups
        .into_iter()
        .find(|group| group.runs.iter().any(|run| run == id))
        .map(|group| group.id))
}

/// The running dashboard, behind the seams the commands use.
///
/// It is the real side of `RunApi`, `RunReporter`, `PrStateRecorder` and `WaitRecorder`.
pub(crate) struct ServerApi;

impl crate::run::begin::RunApi for ServerApi {
    fn create(
        &self,
        title: &str,
        project: &str,
        repository: Option<String>,
        session: Option<&AgentSession>,
        routing: Option<ModelRouting>,
    ) -> Result<String, String> {
        let token = token_file().map_err(|e| e.to_string())?;
        start_run(
            &address()?,
            &token,
            title,
            project,
            repository,
            session,
            routing,
        )
        .map_err(|e| e.to_string())
    }

    fn get(&self, id: &str) -> Result<crate::run::begin::RunSummary, String> {
        let run = get_run(id).map_err(|e| e.to_string())?;
        Ok(crate::run::begin::RunSummary {
            title: run.title,
            finished: matches!(run.status, crate::run::RunStatus::Done),
            blocked: matches!(run.status, crate::run::RunStatus::Blocked),
            worktree: run.worktree,
        })
    }

    fn workspace_ready(&self, id: &str, options: &[&str]) -> Result<(), String> {
        let update = prepare_update(id, options).map_err(|error| error.to_string())?;
        send_lifecycle(
            id,
            &LifecycleRequest::WorkspaceReady {
                update: Box::new(update),
            },
        )
    }

    fn workspace_blocked(&self, id: &str, reason: &str) -> Result<(), String> {
        send_lifecycle(
            id,
            &LifecycleRequest::WorkspaceBlocked {
                reason: reason.into(),
            },
        )
    }

    fn block(&self, id: &str, reason: &str) -> Result<(), String> {
        send_lifecycle(
            id,
            &LifecycleRequest::Block {
                reason: reason.into(),
            },
        )
    }

    fn runs_with_session(
        &self,
        session: &str,
    ) -> Result<Vec<crate::run::begin::SessionRun>, String> {
        let runs = fetch_runs(&address()?).map_err(|e| e.to_string())?;
        Ok(runs
            .into_iter()
            .filter(|run| run.sessions.iter().any(|known| known == session))
            .map(|run| crate::run::begin::SessionRun {
                finished: run.finished_at.is_some(),
                stage: run.stage.name().to_string(),
                status: match run.status {
                    crate::run::RunStatus::Running => "running",
                    crate::run::RunStatus::Blocked => "blocked",
                    crate::run::RunStatus::Done => "done",
                }
                .to_string(),
                id: run.id,
                title: run.title,
            })
            .collect())
    }
}

impl crate::pr::workspace::RunReporter for ServerApi {
    fn report(&self, id: &str, report: &crate::pr::workspace::PrReport) -> Result<(), String> {
        check_run_id(id).map_err(|error| error.to_string())?;
        let update = report.update();
        update.validate()?;
        send_run_update(id, &update).map(|_| ())
    }
}

impl crate::pr::state::PrStateRecorder for ServerApi {
    fn record_pr_state(
        &self,
        id: &str,
        status: &crate::pr::state::PrStatus,
    ) -> Result<bool, String> {
        let body = serde_json::to_vec(status).map_err(|error| error.to_string())?;
        let response =
            post(&format!("/api/runs/{id}/pr-status"), &body).map_err(|error| error.to_string())?;
        serde_json::from_slice(&response).map_err(|error| error.to_string())
    }
}

impl crate::pr::wait::WaitRecorder for ServerApi {
    fn activity(&self, id: &str, text: &str) -> Result<(), String> {
        report(id, &["--activity", text]).map(|_| ())
    }

    fn ci_outcome(
        &self,
        id: &str,
        head: &str,
        outcome: crate::pr::wait::Outcome,
    ) -> Result<(), String> {
        check_run_id(id).map_err(str::to_owned)?;
        let body = serde_json::to_vec(&crate::server::CiOutcomeRequest {
            head: head.to_owned(),
            outcome,
        })
        .map_err(|error| error.to_string())?;
        post(&format!("/api/runs/{id}/ci-outcome"), &body).map_err(|error| error.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{git::fixture::run_git, server::build_rocket, test_support::TestDir};
    use std::{fs, path::Path};

    /// An address nobody listens on: a port the tests' own servers can never be assigned.
    const NOTHING_LISTENS: &str = "127.0.0.1:1";

    /// A real Rocket server on an OS-assigned port, shut down and joined on drop.
    struct TestServer {
        address: String,
        token_file: std::path::PathBuf,
        shutdown: rocket::Shutdown,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl TestServer {
        fn start(path: &Path) -> Self {
            let rocket = build_rocket(path, 0).unwrap();
            let quiet = rocket.figment().clone().merge(("log_level", "off"));
            let (sender, receiver) = std::sync::mpsc::channel();
            let rocket = rocket
                .configure(quiet)
                .attach(rocket::fairing::AdHoc::on_liftoff(
                    "Report test server",
                    move |rocket| {
                        let _ = sender.send((rocket.config().port, rocket.shutdown()));
                        Box::pin(async {})
                    },
                ));
            let thread = std::thread::spawn(move || {
                if let Err(error) = rocket::execute(rocket.launch()) {
                    eprintln!("test server failed: {error}");
                }
            });
            let (port, shutdown) = receiver
                .recv_timeout(Duration::from_secs(10))
                .expect("test server should report its port within 10 seconds");
            Self {
                address: format!("127.0.0.1:{port}"),
                token_file: crate::server::token_path(path),
                shutdown,
                thread: Some(thread),
            }
        }

        fn runs(&self) -> serde_json::Value {
            let mut stream = TcpStream::connect(&self.address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write!(
                stream,
                "GET /api/runs HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
                self.address
            )
            .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            let (headers, body) = response.split_once("\r\n\r\n").unwrap();
            assert!(headers.starts_with("HTTP/1.1 200 "), "response: {response}");
            serde_json::from_str(body).unwrap()
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.shutdown.clone().notify();
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    #[test]
    fn gate_results_and_advance_survive_server_restart() {
        let dir = TestDir::new();
        let repo = dir.0.path().join("repo");
        fs::create_dir(&repo).unwrap();
        run_git(&repo, &["init"]);
        run_git(&repo, &["commit", "--allow-empty", "-m", "Initial"]);
        let path = dir.0.path().join("runs.json");
        let server = TestServer::start(&path);
        let id = start_run(
            &server.address,
            &server.token_file,
            "Review",
            "/work",
            None,
            None,
            None,
        )
        .unwrap();
        prepare_update(
            &id,
            &[
                "--mode",
                "jidoka-balanced",
                "--worktree",
                repo.to_str().unwrap(),
            ],
        )
        .and_then(|update| send_update(&server.address, &server.token_file, &id, &update))
        .unwrap();
        let gate = |body: serde_json::Value| {
            api_post(
                &server.address,
                &server.token_file,
                &format!("/api/runs/{id}/gate"),
                &serde_json::to_vec(&body).unwrap(),
            )
        };
        let manual =
            serde_json::json!({"gate": "verified", "passed": true, "evidence": "reviewed"});
        let error = gate(manual).unwrap_err().to_string();
        assert!(error.contains("comes only from"), "{error}");
        let head = run_git(&repo, &["rev-parse", "HEAD"]);
        gate(serde_json::json!({"gate": "no-actionable-findings", "passed": true, "evidence": "reviewed"}))
            .unwrap();
        for _ in 0..2 {
            let body = serde_json::json!({"gate": "verified", "passed": true, "evidence": "reviewed", "commit": head});
            gate(body).unwrap();
        }
        api_post(
            &server.address,
            &server.token_file,
            &format!("/api/runs/{id}/advance"),
            b"{}",
        )
        .unwrap();
        drop(server);
        let restarted = TestServer::start(&path);
        let run = fetch_run(&restarted.address, &id).unwrap();
        assert_eq!(run.stage, crate::run::Stage::Build);
        assert_eq!(run.gates.len(), 3);
        assert_eq!(run.gates[0].evidence.as_deref(), Some("reviewed"));
        assert_eq!(run.stage_exits[0].stage, crate::run::Stage::Define);
        assert_eq!(run.stage_exits[0].to, Some(crate::run::Stage::Build));
    }

    fn lifecycle(server: &TestServer, id: &str, action: &str, options: &[&str]) {
        let request = crate::run::parse_lifecycle(action, options).unwrap();
        api_post(
            &server.address,
            &server.token_file,
            &format!("/api/runs/{id}/lifecycle"),
            &serde_json::to_vec(&request).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn cli_reports_run_lifecycle_to_real_server_across_restart() {
        let dir = TestDir::new();
        let path = dir.0.path().join("runs.json");
        fs::write(
            &path,
            r#"[{"id":"42","title":"old","gates":[],"project":"/work","stage":"define","status":"running"}]"#,
        )
        .unwrap();
        let server = TestServer::start(&path);
        let id = start_run(
            &server.address,
            &server.token_file,
            "Verify slice",
            "/work",
            None,
            None,
            None,
        )
        .unwrap();
        let ticket = "https://github.com/example/repo/issues/7";
        let update = |options: &[&str]| {
            prepare_update(&id, options)
                .and_then(|update| send_update(&server.address, &server.token_file, &id, &update))
                .unwrap();
            server.runs()[1].clone()
        };
        let before = update(&[
            "--activity",
            "Implementing",
            "--ticket",
            &format!("{ticket} Verify the slice"),
            "--ticket-status",
            &format!("{ticket}=in-progress"),
        ]);
        assert_eq!(before["activity"], "Implementing");
        assert_eq!(before["tickets"][0]["reference"], ticket);
        assert_eq!(before["tickets"][0]["status"], "in-progress");
        lifecycle(&server, &id, "block", &["--reason", "Need credentials"]);
        let blocked = update(&["--activity", "Working on another task"]);
        assert_eq!(blocked["status"], "blocked");
        assert_eq!(blocked["blocking_reason"], "Need credentials");
        assert_eq!(blocked["activity"], "Working on another task");
        lifecycle(
            &server,
            &id,
            "resume",
            &["--source", "User supplied credentials"],
        );
        let resumed = server.runs()[1].clone();
        assert_eq!(resumed["status"], "running");
        assert_eq!(resumed["events"][1]["reason"], "User supplied credentials");
        assert!(resumed["blocking_reason"].is_null());
        assert_eq!(resumed["tickets"][0]["status"], "in-progress");
        let finished = &update(&[
            "--summary",
            "finish=Shipped",
            "--activity",
            "Opened PR",
            "--ticket-status",
            &format!("{ticket}=done"),
        ]);
        assert_eq!(finished["stage"], "define");
        assert_eq!(finished["status"], "running");
        assert_eq!(finished["activity"], "Opened PR");
        assert_eq!(finished["tickets"][0]["status"], "done");
        assert!(finished["updated_at"].as_u64().unwrap() >= before["updated_at"].as_u64().unwrap());

        lifecycle(&server, "42", "block", &["--reason", "Legacy run"]);
        drop(server);

        let restarted = TestServer::start(&path);
        let runs = restarted.runs();
        assert_eq!(runs.as_array().unwrap().len(), 2);
        assert_eq!(&runs[1], finished, "finished run survives restart");
        assert_eq!(runs[0]["id"], "42");
        assert_eq!(runs[0]["title"], "old");
        assert_eq!(runs[0]["stage"], "define");
        assert_eq!(runs[0]["blocking_reason"], "Legacy run");
        assert!(runs[0]["updated_at"].is_u64());
    }

    #[test]
    fn group_commands_work_against_a_real_server_and_a_deleted_group_reports_success() {
        let dir = TestDir::new();
        let server = TestServer::start(&dir.0.path().join("runs.json"));
        let run = |title: &str| {
            start_run(
                &server.address,
                &server.token_file,
                title,
                "/work",
                None,
                None,
                None,
            )
            .unwrap()
        };
        let (first, second) = (run("one"), run("two"));
        let group =
            |words: &[&str]| crate::group_cli::run(words, &server.address, &server.token_file);
        group(&[
            "create",
            "platform",
            "--spec",
            "https://example.com/spec",
            "--run",
            &first,
        ])
        .unwrap();
        let groups = fetch_groups(&server.address).unwrap();
        assert_eq!(groups.len(), 1);
        let id = groups[0].id.clone();
        assert_eq!(groups[0].runs, std::slice::from_ref(&first));

        group(&["add", &id, &second]).unwrap();
        group(&["inspect", &id]).unwrap();
        group(&["inspect", &id, "--json"]).unwrap();
        group(&["list", "--json"]).unwrap();
        assert!(group(&["add", &id, &second]).is_err());
        assert!(group(&["delete", &id]).is_err());
        group(&["remove", &id, &first]).unwrap();
        group(&["remove", &id, &second]).unwrap();
        group(&["delete", &id]).unwrap();
        assert!(fetch_groups(&server.address).unwrap().is_empty());
    }

    #[test]
    fn group_dependency_commands_work_against_a_real_server() {
        let dir = TestDir::new();
        let server = TestServer::start(&dir.0.path().join("runs.json"));
        let run = |title: &str| {
            start_run(
                &server.address,
                &server.token_file,
                title,
                "/work",
                None,
                None,
                None,
            )
            .unwrap()
        };
        let (module, api) = (run("module"), run("api"));
        let group =
            |words: &[&str]| crate::group_cli::run(words, &server.address, &server.token_file);
        group(&[
            "create",
            "platform",
            "--spec",
            "https://example.com/spec",
            "--run",
            &module,
            "--run",
            &api,
        ])
        .unwrap();
        let id = fetch_groups(&server.address).unwrap()[0].id.clone();
        group(&["milestone", "add", &id, "published"]).unwrap();
        let stored = || fetch_groups(&server.address).unwrap().remove(0);
        let milestone = stored().milestones[0].id.clone();
        group(&["depend", &id, &api, "--milestone", &milestone]).unwrap();
        group(&["depend", &id, &api, "--on-pr", &module]).unwrap();
        assert!(group(&["depend", &id, &module, "--on-pr", &api]).is_err());
        assert!(group(&["depend", &id, &api, "--bogus", &module]).is_err());
        assert!(group(&["remove", &id, &api]).is_err());
        assert!(group(&["milestone", "remove", &id, &milestone]).is_err());
        group(&[
            "confirm",
            &id,
            &milestone,
            "--evidence",
            "https://example.com/e",
        ])
        .unwrap();
        assert!(group(&["confirm", &id, &milestone]).is_err());
        group(&["inspect", &id]).unwrap();
        group(&["reopen", &id, &milestone]).unwrap();
        assert!(stored().milestones[0].confirmed_at.is_none());
        for dependency in stored().dependencies {
            group(&["undepend", &id, &dependency.id]).unwrap();
        }
        group(&["milestone", "remove", &id, &milestone]).unwrap();
        assert!(stored().milestones.is_empty());
        group(&["remove", &id, &api]).unwrap();
    }

    #[test]
    fn cli_reports_rejections_and_unreachable_server() {
        let dir = TestDir::new();
        let server = TestServer::start(&dir.0.path().join("runs.json"));
        let missing = prepare_update("123", &[])
            .and_then(|update| send_update(&server.address, &server.token_file, "123", &update))
            .unwrap_err();
        assert!(missing.to_string().contains("Not found"), "{missing}");
        let invalid = prepare_update("12a", &[])
            .and_then(|update| send_update(&server.address, &server.token_file, "12a", &update))
            .unwrap_err();
        assert_eq!(invalid.to_string(), "Invalid run id");
        // Nothing listens on port 1. A port that was just freed could be taken by another test's server.
        let address = NOTHING_LISTENS.to_string();
        let unreachable = start_run(
            &address,
            &server.token_file,
            "task",
            "/work",
            None,
            None,
            None,
        )
        .unwrap_err();
        assert!(
            unreachable
                .to_string()
                .contains(&format!("cannot connect to the Jidoka server at {address}")),
            "{unreachable}"
        );
    }

    /// The server's current CLI token, as the file holds it.
    fn token_of(server: &TestServer) -> String {
        fs::read_to_string(&server.token_file)
            .unwrap()
            .trim()
            .to_string()
    }

    #[test]
    fn cli_keeps_working_after_the_dashboard_restarts_with_a_new_token() {
        let dir = TestDir::new();
        let path = dir.0.path().join("runs.json");
        let first = TestServer::start(&path);
        let id = start_run(
            &first.address,
            &first.token_file,
            "t",
            "/w",
            None,
            None,
            None,
        )
        .unwrap();
        let old = token_of(&first);
        drop(first);
        let second = TestServer::start(&path);
        assert_ne!(token_of(&second), old, "a restart issues a new token");
        prepare_update(&id, &[])
            .and_then(|update| send_update(&second.address, &second.token_file, &id, &update))
            .unwrap();
        assert_eq!(second.runs()[0]["stage"], "define");
    }

    #[test]
    fn missing_or_unreadable_token_file_points_to_the_dashboard_without_the_token() {
        let dir = TestDir::new();
        let server = TestServer::start(&dir.0.path().join("runs.json"));
        let token = token_of(&server);
        fs::remove_file(&server.token_file).unwrap();
        let missing = start_run(
            &server.address,
            &server.token_file,
            "t",
            "/w",
            None,
            None,
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(missing.contains("jidoka dashboard"), "{missing}");
        assert!(!missing.contains(&token), "{missing}");
        // A directory in place of the file is unreadable.
        fs::create_dir(&server.token_file).unwrap();
        let unreadable = prepare_update("1", &[])
            .and_then(|update| send_update(&server.address, &server.token_file, "1", &update))
            .unwrap_err()
            .to_string();
        assert!(unreadable.contains("jidoka dashboard"), "{unreadable}");
        assert!(server.runs().as_array().unwrap().is_empty());
    }

    #[test]
    fn rejected_token_hints_at_restarting_the_dashboard_without_leaking_tokens() {
        let dir = TestDir::new();
        let server = TestServer::start(&dir.0.path().join("runs.json"));
        let real = token_of(&server);
        let stale = dir.0.path().join("stale-token");
        fs::write(&stale, "stale-token-value\n").unwrap();
        let error = start_run(&server.address, &stale, "t", "/w", None, None, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("restart 'jidoka dashboard'"), "{error}");
        assert!(
            !error.contains("stale-token-value") && !error.contains(&real),
            "{error}"
        );
        let error = prepare_update("1", &[])
            .and_then(|update| send_update(&server.address, &stale, "1", &update))
            .unwrap_err()
            .to_string();
        assert!(error.contains("restart 'jidoka dashboard'"), "{error}");
    }

    #[test]
    fn probe_recognises_a_jidoka_dashboard_by_its_info() {
        let dir = TestDir::new();
        let server = TestServer::start(&dir.0.path().join("runs.json"));
        match probe_dashboard(&server.address).unwrap() {
            Probe::Running(info) => {
                assert_eq!(info.pid, std::process::id());
                assert_eq!(info.version, crate::cli::current_build());
            }
            other => panic!("expected a running dashboard, got {other:?}"),
        }
    }

    /// A policy file with an entry for each agent; the models tell the entries apart.
    fn both_agents(claude_model: &str, codex_model: &str) -> String {
        format!(
            r#"{{"agents":{{
                "claude":{{"stages":{{"check":{{"model":"{claude_model}"}}}}}},
                "codex":{{"stages":{{"check":{{"model":"{codex_model}","effort":"high"}}}}}}}}}}"#
        )
    }

    #[test]
    fn a_run_keeps_the_selection_it_started_with_when_the_policy_file_changes() {
        use crate::{agent::Agent, run::Stage};
        let dir = TestDir::new();
        let server = TestServer::start(&dir.0.path().join("runs.json"));
        let policy = dir.0.path().join("model-routing.json");
        fs::write(&policy, both_agents("opus", "gpt-6-astra")).unwrap();
        let codex = crate::routing::load(&policy, Some(Agent::Codex))
            .unwrap()
            .selection;
        let id = start_run(
            &server.address,
            &server.token_file,
            "Routed",
            "/work",
            None,
            None,
            codex,
        )
        .unwrap();
        fs::write(&policy, both_agents("opus", "gpt-6-luna")).unwrap();
        prepare_update(&id, &["--activity", "go"])
            .and_then(|update| send_update(&server.address, &server.token_file, &id, &update))
            .unwrap();
        // The run holds only the Codex entry as it was at the start, and a continued session sees the same.
        let run = fetch_run(&server.address, &id).unwrap();
        assert!(
            crate::run::inspect::render(&run, crate::run::AgentLiveness::Unknown)
                .contains("Model routing codex")
        );
        let routing = run.model_routing.unwrap();
        assert_eq!(routing.agent, Agent::Codex);
        assert_eq!(routing.stages[&Stage::Check].model, "gpt-6-astra");
        assert_eq!(routing.stages.len(), 1);
        // A per-run override keeps working on the recorded selection.
        prepare_update(&id, &["--model-routing", "check=opus:low"])
            .and_then(|update| send_update(&server.address, &server.token_file, &id, &update))
            .unwrap();
        let run = fetch_run(&server.address, &id).unwrap();
        assert!(
            run.model_routing
                .unwrap()
                .overrides
                .contains_key(&Stage::Check)
        );
        // A run started now reads the new file, and a Claude run gets the Claude entry, never Codex's.
        let codex = crate::routing::load(&policy, Some(Agent::Codex))
            .unwrap()
            .selection;
        let next = start_run(
            &server.address,
            &server.token_file,
            "Next",
            "/work",
            None,
            None,
            codex,
        )
        .unwrap();
        let run = fetch_run(&server.address, &next).unwrap();
        assert_eq!(
            run.model_routing.unwrap().stages[&Stage::Check].model,
            "gpt-6-luna"
        );
        let claude = crate::routing::load(&policy, Some(Agent::Claude))
            .unwrap()
            .selection;
        let third = start_run(
            &server.address,
            &server.token_file,
            "Claude",
            "/work",
            None,
            None,
            claude,
        )
        .unwrap();
        let routing = fetch_run(&server.address, &third)
            .unwrap()
            .model_routing
            .unwrap();
        assert_eq!(routing.agent, Agent::Claude);
        assert_eq!(routing.stages[&Stage::Check].model, "opus");
    }

    #[test]
    fn inspect_reads_back_the_context_a_session_recorded() {
        let dir = TestDir::new();
        let server = TestServer::start(&dir.0.path().join("runs.json"));
        let id = start_run(
            &server.address,
            &server.token_file,
            "Continue me",
            "/work/repo.worktrees/x",
            Some("/work/repo".into()),
            None,
            None,
        )
        .unwrap();
        prepare_update(
            &id,
            &[
                "--mode",
                "jidoka-balanced",
                "--worktree",
                "/work/repo.worktrees/x",
                "--branch",
                "feature/x",
                "--base-commit",
                "abc1234",
                "--spec",
                "https://github.com/o/r/issues/1",
                "--pr",
                "https://github.com/o/r/pull/2",
                "--ticket",
                "https://github.com/o/r/issues/3 Build the thing",
                "--ticket",
                "docs/t.md Document it",
                "--ticket-status",
                "https://github.com/o/r/issues/3=done",
                "--summary",
                "define=Spec and two tickets",
            ],
        )
        .and_then(|update| send_update(&server.address, &server.token_file, &id, &update))
        .unwrap();
        lifecycle(&server, &id, "block", &["--reason", "Need a decision"]);
        let run = fetch_run(&server.address, &id).unwrap();
        let text = crate::run::inspect::render(&run, run.agent_liveness(false, 0));
        for expected in [
            "Stage         define (blocked)",
            "Status reason Need a decision",
            "Agent         stopped",
            "Mode          jidoka-balanced",
            "Repository    /work/repo",
            "Worktree      /work/repo.worktrees/x",
            "Branch        feature/x",
            "Base commit   abc1234",
            "Pull request  https://github.com/o/r/pull/2",
            "Tickets       1 of 2 done",
            "[done       ] https://github.com/o/r/issues/3 Build the thing",
            "[pending    ] docs/t.md Document it",
            "define: Spec and two tickets",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
        assert!(!text.contains("unknown"), "{text}");

        let missing = fetch_run(&server.address, "123").unwrap_err();
        assert!(missing.to_string().contains("Not found"), "{missing}");
        assert_eq!(
            fetch_run(&server.address, "1x").unwrap_err().to_string(),
            "Invalid run id"
        );
        let rejected = prepare_update(&id, &["--ticket-status", "ghost=done"])
            .and_then(|update| send_update(&server.address, &server.token_file, &id, &update))
            .unwrap_err();
        assert!(
            rejected.to_string().contains("No ticket ghost"),
            "{rejected}"
        );
    }
}
