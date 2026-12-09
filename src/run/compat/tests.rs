use super::*;
use crate::{
    cli::Command,
    git::fixture::{TestGit, run_git},
};
use std::fs;
use tempfile::TempDir;

/// A repository whose base commit is its HEAD, and a separate main checkout with `.jidoka/jidoka.toml` (none
/// when `None`), as for a linked worktree; a logs folder outside both.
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
        run_git(&repo, &["commit", "-q", "--allow-empty", "-m", "Initial"]);
        let main = dir.path().join("main");
        fs::create_dir_all(main.join(".jidoka")).unwrap();
        if let Some(config) = config {
            fs::write(main.join(".jidoka/jidoka.toml"), config).unwrap();
        }
        let mut run = crate::run::tests::sample_run();
        run.worktree = Some(repo.to_string_lossy().into_owned());
        run.repository = Some(main.to_string_lossy().into_owned());
        run.base_commit = Some(run_git(&repo, &["rev-parse", "HEAD"]));
        Self { dir, run }
    }

    fn logs(&self) -> PathBuf {
        self.dir.path().join("logs")
    }

    /// Runs the compatibility command; returns what ran and the reports it recorded.
    fn compat(&self) -> (Result<Compat, String>, Vec<String>) {
        let mut recorded = Vec::new();
        let compat = compat_and_record(&self.run, &self.logs(), &TestGit::default(), |report| {
            crate::run::check_text("Run report", report, MAX_TEXT_BYTES)?;
            recorded.push(report.to_owned());
            Ok(())
        });
        (compat, recorded)
    }
}

#[test]
fn a_passing_command_gets_the_base_commit_and_records_its_outcome() {
    // `git cat-file -e <commit>` succeeds only when {base} became a commit that exists.
    let project = Project::new(Some(
        "[verify]\ncommand = [\"git\", \"--version\"]\n[compat]\ncommand = [\"git\", \"cat-file\", \"-e\", \"{base}\"]\n",
    ));
    let (compat, recorded) = project.compat();
    let Ok(Compat::Ran(ran)) = compat else {
        panic!("expected the command to run, got {compat:?}");
    };
    assert!(ran.passed, "{}", ran.report);
    let base = project.run.base_commit.as_deref().unwrap();
    assert_eq!(recorded, std::slice::from_ref(&ran.report));
    assert!(
        ran.report
            .starts_with("Compatibility command `git cat-file -e {base}` exited 0 in "),
        "{}",
        ran.report
    );
    assert!(
        ran.report.contains(&format!(
            "against base {} at HEAD {}",
            &base[..12],
            &base[..12]
        )),
        "{}",
        ran.report
    );
    let output = CompatCommand::render(&"1".into(), Compat::Ran(ran)).unwrap();
    assert_eq!(output.exit_code, 0);
    assert!(
        output.stdout.contains("passed for run 1"),
        "{}",
        output.stdout
    );
}

#[test]
fn a_failing_command_is_recorded_and_exits_non_zero_with_the_log_tail() {
    let project = Project::new(Some(
        "[compat]\ncommand = [\"git\", \"--no-such-option\"]\n",
    ));
    let (compat, recorded) = project.compat();
    let Ok(Compat::Ran(ran)) = compat else {
        panic!("expected the command to run, got {compat:?}");
    };
    assert!(!ran.passed);
    assert_eq!(recorded.len(), 1);
    assert!(
        ran.report
            .starts_with("Compatibility command `git --no-such-option` exited "),
        "{}",
        ran.report
    );
    let log = fs::read_dir(project.logs())
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert!(log.file_name().to_string_lossy().starts_with("compat-"));
    assert!(
        ran.report
            .ends_with(&format!("log {}", log.path().display()))
    );
    let output = CompatCommand::render(&"1".into(), Compat::Ran(ran)).unwrap();
    assert_eq!(output.exit_code, 1);
    assert!(
        output.stdout.contains("no-such-option"),
        "{}",
        output.stdout
    );
    assert!(
        output.stderr.contains("Finding under `compatibility`"),
        "{}",
        output.stderr
    );
}

#[test]
fn without_a_compat_table_nothing_runs_or_is_recorded() {
    for config in [None, Some("[verify]\ncommand = [\"git\", \"--version\"]\n")] {
        let project = Project::new(config);
        let (compat, recorded) = project.compat();
        let Ok(Compat::NotConfigured(path)) = compat else {
            panic!("expected no command for {config:?}, got {compat:?}");
        };
        assert!(path.ends_with(".jidoka/jidoka.toml"));
        assert!(recorded.is_empty());
        assert!(!project.logs().exists());
        let output = CompatCommand::render(&"1".into(), Compat::NotConfigured(path)).unwrap();
        assert_eq!(output.exit_code, 0);
        assert!(
            output
                .stdout
                .starts_with("No compatibility command is configured in ")
        );
    }
}
