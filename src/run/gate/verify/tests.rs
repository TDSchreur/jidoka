use super::*;
use crate::{
    cli::Command,
    git::fixture::{TestGit, run_git},
    run::{
        Mode, Stage,
        gate::{GateCommand, record, request::GateRequest},
    },
};
use std::fs;
use tempfile::TempDir;

/// A repository whose worktree has no `jidoka.toml`: the config (none when `None`) is in `.jidoka/` of a
/// separate main checkout the run records, as for a linked worktree. A Build run and a logs folder outside it.
struct Project {
    dir: TempDir,
    run: Run,
}

impl Project {
    fn new(config: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        fs::create_dir(&repo).unwrap();
        run_git(&repo, &["init", "-q"]);
        let main = dir.path().join("main");
        fs::create_dir_all(main.join(".jidoka")).unwrap();
        if let Some(config) = config {
            fs::write(main.join(".jidoka/jidoka.toml"), config).unwrap();
        }
        run_git(&repo, &["commit", "-q", "--allow-empty", "-m", "Initial"]);
        let mut run = crate::run::gate::tests::run(Stage::Build);
        run.worktree = Some(repo.to_string_lossy().into_owned());
        run.repository = Some(main.to_string_lossy().into_owned());
        Self { dir, run }
    }

    fn repo(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    fn logs(&self) -> PathBuf {
        self.dir.path().join("logs")
    }

    fn head(&self) -> String {
        run_git(&self.repo(), &["rev-parse", "HEAD"])
    }

    /// Verifies `gate` and records the result on the run as the server would; returns what ran.
    fn verify(&mut self, gate: Gate) -> Result<Verification, String> {
        let git = TestGit::default();
        let mut recorded = None;
        let verification = verify_and_record(&self.run, gate, &self.logs(), &git, |result| {
            recorded = Some(record(&self.run, result, &git)?);
            Ok(())
        });
        self.run.gates.extend(recorded);
        verification
    }
}

const PASSES: &str = "[verify]\ncommand = [\"git\", \"--version\"]\n";
const FAILS: &str = "[verify]\ncommand = [\"git\", \"--no-such-option\"]\n";

#[test]
fn a_passing_command_is_recorded_on_head_with_its_evidence() {
    let mut project = Project::new(Some(PASSES));
    let verification = project.verify(Gate::Verified).unwrap();
    assert!(verification.passed);
    assert!(verification.tail.is_none());
    let [result] = &project.run.gates[..] else {
        panic!("expected one result, got {:?}", project.run.gates);
    };
    assert!(result.passed);
    assert_eq!(result.commit.as_deref(), Some(project.head().as_str()));
    let evidence = result.evidence.as_deref().unwrap();
    assert!(
        evidence.starts_with("`git --version` exited 0 in "),
        "{evidence}"
    );
    let log = fs::read_dir(project.logs())
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert!(log.file_name().to_string_lossy().starts_with("verified-"));
    assert!(evidence.ends_with(&format!("log {}", log.path().display())));
    assert!(
        fs::read_to_string(log.path())
            .unwrap()
            .contains("git version")
    );

    let moved = Record {
        gate: Gate::Verified,
        passed: true,
        evidence: None,
        check: None,
        commit: Some("0000000".into()),
    };
    let error = record(&project.run, moved, &TestGit::default()).unwrap_err();
    assert!(error.contains("HEAD moved"), "{error}");
}

#[test]
fn a_failing_command_is_recorded_and_the_command_exits_non_zero_with_the_log_tail() {
    let mut project = Project::new(Some(FAILS));
    let verification = project.verify(Gate::Verified).unwrap();
    assert!(!verification.passed);
    assert!(!project.run.gates[0].passed);
    assert!(
        verification
            .evidence
            .starts_with("`git --no-such-option` exited ")
    );
    let tail = verification.tail.as_deref().unwrap();
    assert!(tail.contains("no-such-option"), "{tail}");
    let output = GateCommand::render(
        &("1".into(), GateRequest::Verify(Gate::Verified)),
        Some(verification),
    )
    .unwrap();
    assert_eq!(output.exit_code, 1);
    assert!(output.stdout.contains("no-such-option"));
    assert!(output.stderr.starts_with("verified failed for run 1: "));
}

#[test]
fn without_a_command_or_with_uncommitted_changes_nothing_runs_or_is_recorded() {
    let mut missing = Project::new(None);
    let error = missing.verify(Gate::Verified).unwrap_err();
    assert!(
        error.contains(".jidoka/jidoka.toml does not exist"),
        "{error}"
    );
    assert!(error.contains("[verify]"), "{error}");

    let mut dirty = Project::new(Some(PASSES));
    fs::write(dirty.repo().join("notes.txt"), "work in progress").unwrap();
    let error = dirty.verify(Gate::Verified).unwrap_err();
    assert!(error.contains("uncommitted changes"), "{error}");
    assert!(error.contains("notes.txt"), "{error}");

    for project in [&missing, &dirty] {
        assert!(project.run.gates.is_empty());
        assert!(!project.logs().exists());
    }
}

#[test]
fn tickets_verified_runs_the_ticket_command_and_records_the_attempt() {
    let config =
        "[verify]\ncommand = [\"git\", \"--no-such-option\"]\nticket = [\"git\", \"--version\"]\n";
    let mut project = Project::new(Some(config));
    let error = project.verify(Gate::TicketsVerified).unwrap_err();
    assert!(error.contains("Full Build"), "{error}");

    project.run.mode = Some(Mode::Full);
    project.run.unticketed_attempt = Some(1);
    let verification = project.verify(Gate::TicketsVerified).unwrap();
    assert!(verification.passed, "{}", verification.evidence);
    assert!(verification.evidence.starts_with("`git --version` "));
    let result = &project.run.gates[0];
    assert_eq!(result.gate, Gate::TicketsVerified);
    assert_eq!(result.work_attempt, Some(1));
    assert_eq!(result.commit.as_deref(), Some(project.head().as_str()));
}

#[test]
fn a_long_command_is_shortened_so_the_evidence_fits() {
    let log = Path::new("/data/logs/7/verified-1.log");
    let command = vec!["make".to_string(), "é".repeat(MAX_EVIDENCE_BYTES)];
    let shown = shown_command(&command, log).unwrap();
    assert!(
        shown.starts_with("make é") && shown.ends_with('…'),
        "{shown}"
    );
    let worst = Outcome {
        success: false,
        exit_code: None,
        timed_out: false,
        duration: std::time::Duration::from_secs(u64::MAX / 1000),
    };
    assert!(evidence(&shown, &worst, u64::MAX, log).len() <= MAX_EVIDENCE_BYTES);
    let short = vec!["make".to_string(), "check".to_string()];
    assert_eq!(shown_command(&short, log).unwrap(), "make check");
}
