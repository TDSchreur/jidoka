//! The project's verification and compatibility commands: read from `.jidoka/jidoka.toml` in the main checkout (never
//! committed) and run without a shell, with their output in a log file and a timeout. Interrupting Jidoka while one runs
//! stops it too.

use crate::program::{program_in, program_on_path};
use serde::Deserialize;
use std::{
    ffi::OsString,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{self, Child, Command, ExitStatus, Stdio},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

/// The file in the main checkout that names the verification and compatibility commands. `.jidoka/` is kept out of git, so
/// linked worktrees do not have it: read it from the checkout the run belongs to.
pub(crate) const CONFIG_FILE: &str = ".jidoka/jidoka.toml";

/// How long verification may run when `timeout-minutes` is not set, and how long the compatibility command
/// may run: long enough for a full build and test run, short enough that a hanging command does not block a
/// run for hours.
const DEFAULT_TIMEOUT_MINUTES: u64 = 30;

/// How often the runner checks whether the command has finished. Short enough that a fast command is not
/// slowed down noticeably, long enough not to keep a CPU busy.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// The exit status of a Jidoka that was interrupted: 128 plus the number of SIGINT, as shells report it.
pub(crate) const INTERRUPTED_EXIT_CODE: i32 = 130;

/// The shape of `.jidoka/jidoka.toml`, shown when the file is missing or wrong.
const EXPECTED_SHAPE: &str = r#"Expected shape (commands are argument arrays, started without a shell):

[verify]
command = ["make", "check"]                # required: the full verification
ticket = ["make", "check-quick"]           # optional: per ticket; falls back to command
timeout-minutes = 30                       # optional: default 30
windows-command = ["pwsh", "-File", "check.ps1"]   # optional: falls back to command
windows-ticket = ["pwsh", "-File", "check.ps1", "-Quick"]  # optional: falls back to windows-command, ticket, command

[compat]                                   # optional: what `jidoka run compat` runs
command = ["cargo", "semver-checks", "--baseline-rev", "{base}"]   # required in [compat]; {base} is the base commit
windows-command = ["pwsh", "-File", "compat.ps1", "{base}"]   # optional: falls back to command"#;

/// Which verification to run: the full one, or the quicker one for a single ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    Full,
    Ticket,
}

/// The `[verify]` settings of a project, with every command checked to name a program.
#[derive(Debug)]
pub(crate) struct VerifyConfig {
    command: Vec<String>,
    ticket: Option<Vec<String>>,
    windows_command: Option<Vec<String>>,
    windows_ticket: Option<Vec<String>>,
    timeout: Duration,
}

impl VerifyConfig {
    /// The command to run for `scope` on this platform, after the fallbacks.
    pub(crate) fn command(&self, scope: Scope) -> &[String] {
        self.command_for(scope, cfg!(windows))
    }

    /// The command for `scope` on Windows or Linux. On Linux `ticket` falls back to `command`; on Windows
    /// `windows-ticket` falls back to `windows-command`, then `ticket`, then `command`.
    fn command_for(&self, scope: Scope, windows: bool) -> &[String] {
        let candidates = match (scope, windows) {
            (Scope::Full, false) => vec![],
            (Scope::Ticket, false) => vec![&self.ticket],
            (Scope::Full, true) => vec![&self.windows_command],
            (Scope::Ticket, true) => {
                vec![&self.windows_ticket, &self.windows_command, &self.ticket]
            }
        };
        candidates
            .into_iter()
            .find_map(Option::as_ref)
            .unwrap_or(&self.command)
    }

    /// How long the command may run before it is stopped.
    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
    }
}

/// The `[compat]` settings of a project: the contract-diff command, checked to name a program.
#[derive(Debug)]
pub(crate) struct CompatConfig {
    command: Vec<String>,
    windows_command: Option<Vec<String>>,
}

impl CompatConfig {
    /// The command to run on this platform, with `{base}` still in it.
    pub(crate) fn command(&self) -> &[String] {
        self.command_for(cfg!(windows))
    }

    /// The command on Windows or Linux: `windows-command` on Windows when set, else `command`.
    fn command_for(&self, windows: bool) -> &[String] {
        match &self.windows_command {
            Some(command) if windows => command,
            _ => &self.command,
        }
    }

    /// How long the command may run before it is stopped.
    pub(crate) fn timeout(&self) -> Duration {
        Duration::from_secs(DEFAULT_TIMEOUT_MINUTES * 60)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    verify: Option<VerifySection>,
    compat: Option<CompatSection>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct CompatSection {
    command: Vec<String>,
    windows_command: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct VerifySection {
    command: Option<Vec<String>>,
    ticket: Option<Vec<String>>,
    timeout_minutes: Option<u64>,
    windows_command: Option<Vec<String>>,
    windows_ticket: Option<Vec<String>>,
}

/// Reads the `[verify]` settings from `.jidoka/jidoka.toml` in `dir`, the main checkout.
///
/// # Errors
///
/// Returns a message with the expected file shape when the file is missing, cannot be parsed, has unknown
/// keys or has no `[verify] command`, and when a command is empty or the timeout is zero.
pub(crate) fn read_config(dir: &Path) -> Result<VerifyConfig, String> {
    let path = dir.join(CONFIG_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(format!(
                "{} does not exist, so Jidoka does not know how to verify this project. Run /jidoka-setup \
                 in the main checkout, or create the file there; `.jidoka/` is not committed.\n\n{EXPECTED_SHAPE}",
                path.display()
            ));
        }
        Err(error) => return Err(format!("{} could not be read: {error}", path.display())),
    };
    parse_config(&text, &path)
}

/// Reads the `[verify]` settings from `text`, the contents of the file at `path`.
///
/// # Errors
///
/// The same as [`read_config`], apart from the file being missing or unreadable.
pub(crate) fn parse_config(text: &str, path: &Path) -> Result<VerifyConfig, String> {
    let file = parse_file(text, path)?;
    let Some(VerifySection {
        command: Some(command),
        ticket,
        timeout_minutes,
        windows_command,
        windows_ticket,
    }) = file.verify
    else {
        return Err(format!(
            "{} has no `[verify] command`, so Jidoka does not know how to verify this project.\n\n\
             {EXPECTED_SHAPE}",
            path.display()
        ));
    };
    let named = [
        ("command", Some(&command)),
        ("ticket", ticket.as_ref()),
        ("windows-command", windows_command.as_ref()),
        ("windows-ticket", windows_ticket.as_ref()),
    ];
    check_programs("verify", &named, path)?;
    let minutes = timeout_minutes.unwrap_or(DEFAULT_TIMEOUT_MINUTES);
    if minutes == 0 {
        return Err(format!(
            "`[verify] timeout-minutes` in {} must be at least 1",
            path.display()
        ));
    }
    Ok(VerifyConfig {
        command,
        ticket,
        windows_command,
        windows_ticket,
        timeout: Duration::from_secs(minutes.saturating_mul(60)),
    })
}

/// Reads the `[compat]` settings from `.jidoka/jidoka.toml` in `dir`, the main checkout; `None` when the file
/// or the table is missing. `[verify]` is not needed.
///
/// # Errors
///
/// Returns a message when the file cannot be read or parsed, has unknown keys, or a `[compat]` command is
/// empty.
pub(crate) fn read_compat_config(dir: &Path) -> Result<Option<CompatConfig>, String> {
    let path = dir.join(CONFIG_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => parse_compat_config(&text, &path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{} could not be read: {error}", path.display())),
    }
}

/// Reads the `[compat]` settings from `text`, the contents of the file at `path`.
///
/// # Errors
///
/// The same as [`read_compat_config`], apart from the file being unreadable.
pub(crate) fn parse_compat_config(text: &str, path: &Path) -> Result<Option<CompatConfig>, String> {
    let Some(CompatSection {
        command,
        windows_command,
    }) = parse_file(text, path)?.compat
    else {
        return Ok(None);
    };
    let named = [
        ("command", Some(&command)),
        ("windows-command", windows_command.as_ref()),
    ];
    check_programs("compat", &named, path)?;
    Ok(Some(CompatConfig {
        command,
        windows_command,
    }))
}

/// The whole file, with only its syntax and keys checked.
fn parse_file(text: &str, path: &Path) -> Result<ConfigFile, String> {
    toml::from_str(text)
        .map_err(|error| format!("{} is not valid: {error}\n{EXPECTED_SHAPE}", path.display()))
}

/// Refuses a command of `[table]` that names no program, such as `[]` or `[""]`.
fn check_programs(
    table: &str,
    named: &[(&str, Option<&Vec<String>>)],
    path: &Path,
) -> Result<(), String> {
    for (key, value) in named {
        if value.is_some_and(|argv| argv.first().is_none_or(String::is_empty)) {
            return Err(format!(
                "`[{table}] {key}` in {} must name a program and its arguments, such as [\"make\", \"check\"]",
                path.display()
            ));
        }
    }
    Ok(())
}

/// How a verification command ended.
#[derive(Debug)]
pub(crate) struct Outcome {
    /// Whether the command exited with status 0 before the timeout.
    pub(crate) success: bool,
    /// The exit code; `None` when the command timed out or was ended by a signal.
    pub(crate) exit_code: Option<i32>,
    /// Whether the command was stopped because it ran past the timeout.
    pub(crate) timed_out: bool,
    /// How long the command ran.
    pub(crate) duration: Duration,
}

/// Why a verification command gave no [`Outcome`].
#[derive(Debug)]
pub(crate) enum RunError {
    /// Jidoka was interrupted, with Ctrl-C or a termination signal, and stopped the command.
    Interrupted,
    /// The command could not be started or waited for; the message says why.
    Failed(String),
}

/// Runs `command` (program and arguments, no shell) in `working_dir` with stdin closed and the variables
/// `env` added to its environment, writing stdout and stderr to the new file `log_path`, and stops it, with
/// the programs it started, after `timeout`.
///
/// When Jidoka is interrupted meanwhile, the command and the programs it started are stopped as well.
///
/// # Errors
///
/// Returns [`RunError::Interrupted`] when Jidoka was interrupted, and [`RunError::Failed`] when `command` is
/// empty, the interrupt handler cannot be installed, the log file cannot be created or the program cannot be
/// started or waited for.
pub(crate) fn run(
    command: &[String],
    working_dir: &Path,
    log_path: &Path,
    timeout: Duration,
    env: &[(&str, &str)],
) -> Result<Outcome, RunError> {
    let Some((program, args)) = command.split_first() else {
        return Err(RunError::Failed("the verification command is empty".into()));
    };
    handle_interrupts().map_err(RunError::Failed)?;
    INTERRUPTED.store(false, Ordering::SeqCst);
    COMMAND_RUNS.store(true, Ordering::SeqCst);
    let started = Instant::now();
    let ended = start(program, args, working_dir, log_path, env).and_then(|mut child| {
        wait(&mut child, timeout, &INTERRUPTED)
            .map_err(|error| format!("waiting for `{program}` failed: {error}"))
    });
    COMMAND_RUNS.store(false, Ordering::SeqCst);
    // An interrupt that arrived just as the command ended still counts, so no result is recorded.
    if INTERRUPTED.swap(false, Ordering::SeqCst) {
        return Err(RunError::Interrupted);
    }
    let (success, exit_code, timed_out) = match ended.map_err(RunError::Failed)? {
        Ended::Exited(status) => (status.success(), status.code(), false),
        Ended::TimedOut => (false, None, true),
        Ended::Interrupted => return Err(RunError::Interrupted),
    };
    Ok(Outcome {
        success,
        exit_code,
        timed_out,
        duration: started.elapsed(),
    })
}

/// Set by the interrupt handler while a verification command runs, so [`run`] stops it.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// Whether a verification command runs. Without one, the interrupt handler ends Jidoka at once.
static COMMAND_RUNS: AtomicBool = AtomicBool::new(false);

/// Installs, once per process, the handler for Ctrl-C and termination (SIGINT, SIGTERM and SIGHUP on Linux;
/// Ctrl-C, Ctrl-Break and closing the console on Windows).
///
/// The command runs in its own process group on Linux, out of reach of the terminal's Ctrl-C, so Jidoka
/// catches the interrupt and stops the command itself. While no command runs, the handler ends Jidoka with
/// [`INTERRUPTED_EXIT_CODE`], as the interrupt would have without a handler.
fn handle_interrupts() -> Result<(), String> {
    static INSTALLED: OnceLock<Result<(), String>> = OnceLock::new();
    INSTALLED
        .get_or_init(|| {
            ctrlc::set_handler(|| {
                if COMMAND_RUNS.load(Ordering::SeqCst) {
                    INTERRUPTED.store(true, Ordering::SeqCst);
                } else {
                    process::exit(INTERRUPTED_EXIT_CODE);
                }
            })
            .map_err(|error| format!("the handler for Ctrl-C could not be installed: {error}"))
        })
        .clone()
}

/// Starts `program` with `args` in `working_dir` with stdin closed, `env` added to its environment and stdout
/// and stderr going to the new file `log_path`. On Linux it gets its own process group; see
/// [`start_in_own_group`].
fn start(
    program: &str,
    args: &[String],
    working_dir: &Path,
    log_path: &Path,
    env: &[(&str, &str)],
) -> Result<Child, String> {
    let log = create_log(log_path)
        .map_err(|error| format!("{} could not be created: {error}", log_path.display()))?;
    let log_for_stderr = log
        .try_clone()
        .map_err(|error| format!("{} could not be opened twice: {error}", log_path.display()))?;
    let mut command = Command::new(resolve_program(program, working_dir));
    command
        .args(args)
        .envs(env.iter().copied())
        .current_dir(working_dir)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log_for_stderr);
    start_in_own_group(&mut command);
    command.spawn().map_err(|error| {
        format!(
            "`{program}` could not be started in {}: {error}",
            working_dir.display()
        )
    })
}

fn create_log(log_path: &Path) -> io::Result<File> {
    if let Some(folder) = log_path.parent() {
        fs::create_dir_all(folder)?;
    }
    File::create(log_path)
}

/// What to start for `program`: a path with a folder in it, such as `scripts/verify`, is taken relative to
/// the working directory; a bare name is looked up on `PATH` so Windows `.cmd` launchers start too.
fn resolve_program(program: &str, working_dir: &Path) -> PathBuf {
    resolve_program_in(program, working_dir, std::env::var_os("PATH"))
}

/// [`resolve_program`] with `path` as the value of `PATH`, so a test does not have to change it for the
/// whole process.
fn resolve_program_in(program: &str, working_dir: &Path, path: Option<OsString>) -> PathBuf {
    if Path::new(program).components().count() > 1 {
        working_dir.join(program)
    } else {
        path.map_or_else(|| PathBuf::from(program), |path| program_in(program, &path))
    }
}

/// How a started command ended.
#[derive(Debug)]
enum Ended {
    Exited(ExitStatus),
    TimedOut,
    Interrupted,
}

/// Waits for `child` to exit. When it still runs at `timeout`, or once `interrupted` is set, it is killed
/// with the programs it started.
fn wait(child: &mut Child, timeout: Duration, interrupted: &AtomicBool) -> io::Result<Ended> {
    let deadline = Instant::now() + timeout;
    loop {
        let exited = match child.try_wait() {
            Ok(exited) => exited,
            Err(error) => {
                // Jidoka cannot tell whether the command still runs, so it stops it before giving up.
                let _ = kill_tree(child);
                let _ = child.wait();
                return Err(error);
            }
        };
        if let Some(status) = exited {
            return Ok(Ended::Exited(status));
        }
        let ended = if interrupted.load(Ordering::SeqCst) {
            Ended::Interrupted
        } else if Instant::now() >= deadline {
            Ended::TimedOut
        } else {
            thread::sleep(POLL_INTERVAL);
            continue;
        };
        kill_tree(child)?;
        child.wait()?;
        return Ok(ended);
    }
}

/// Gives the command its own process group on Linux, so that at the timeout the group can be killed with
/// everything the command started, such as the `cargo test` a verification script runs.
///
/// The terminal sends Ctrl-C only to its foreground process group, which the command is no longer in, so
/// Jidoka catches the interrupt and kills the group itself; see [`handle_interrupts`].
#[cfg(unix)]
fn start_in_own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

/// Windows needs no group: `taskkill /T` finds the programs the command started by their parent process.
#[cfg(not(unix))]
fn start_in_own_group(_command: &mut Command) {}

/// Kills `child` and the programs it started, so none of them keeps running and keeps the log open. Kills
/// only `child` when that fails, for example because the kill program is missing.
///
/// `child` must not have been waited for yet: until then its process ID, which is also its process group
/// ID on Linux, cannot be given to another process.
fn kill_tree(child: &mut Child) -> io::Result<()> {
    let killed = kill_tree_command(child.id())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if killed { Ok(()) } else { child.kill() }
}

/// `kill -KILL -- -<pid>`: kills the process group that the child leads (see [`start_in_own_group`]).
#[cfg(unix)]
fn kill_tree_command(pid: u32) -> Command {
    let mut command = Command::new(kill_program());
    command.args(["-KILL", "--", &format!("-{pid}")]);
    command
}

/// `/bin/kill` or `/usr/bin/kill`, so another `kill` earlier on `PATH` is not started; the one on `PATH`
/// when neither exists.
#[cfg(unix)]
fn kill_program() -> PathBuf {
    ["/bin/kill", "/usr/bin/kill"]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .unwrap_or_else(|| program_on_path("kill"))
}

/// `taskkill /T /F /PID <pid>`: kills the process and, by parent process, everything it started.
#[cfg(not(unix))]
fn kill_tree_command(pid: u32) -> Command {
    let mut command = Command::new(taskkill_program());
    command.args(["/T", "/F", "/PID", &pid.to_string()]);
    command
}

/// `taskkill.exe` in the Windows system folder, so another `taskkill` earlier on `PATH` is not started; the
/// one on `PATH` when the system folder is unknown.
#[cfg(not(unix))]
fn taskkill_program() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32").join("taskkill.exe"))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| program_on_path("taskkill"))
}

/// The last `lines` lines of the log file at `path`, joined with newlines. Output that is not UTF-8 is
/// shown with replacement characters.
///
/// # Errors
///
/// Returns the error when the file cannot be read.
pub(crate) fn log_tail(path: &Path, lines: usize) -> io::Result<String> {
    let bytes = fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    Ok(all[start..].join("\n"))
}

#[cfg(test)]
mod tests;
