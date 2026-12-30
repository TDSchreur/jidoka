//! Reading a shell command line without running it: where its commands start, their words, and which runs
//! a Jidoka command in it names. Used to find the sessions that belong to a run and to classify requests.

use crate::usage::powershell;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

/// The longest command read: a patch or a here-document can carry whole files.
pub(crate) const MAX_COMMAND_BYTES: usize = 64 * 1024;

/// `command` cut to `MAX_COMMAND_BYTES`, at a character boundary.
fn truncate(command: &str) -> &str {
    if command.len() <= MAX_COMMAND_BYTES {
        return command;
    }
    let mut end = MAX_COMMAND_BYTES;
    while !command.is_char_boundary(end) {
        end -= 1;
    }
    &command[..end]
}

/// Which syntax a command is written in; the tool that ran it says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shell {
    /// Bash and other POSIX shells.
    Posix,
    PowerShell,
}

impl Shell {
    /// The shell a program name or path starts: PowerShell for `pwsh` and `powershell`, else POSIX.
    pub(crate) fn of_program(program: &str) -> Self {
        let name = program_name(program).to_ascii_lowercase();
        match name.strip_suffix(".exe").unwrap_or(&name) {
            "pwsh" | "powershell" => Shell::PowerShell,
            _ => Shell::Posix,
        }
    }

    /// The key of a variable in [`Variables`]. PowerShell names ignore case and are kept apart from the
    /// Bash ones of the same session by a `$`.
    fn variable_key(self, name: &str) -> Cow<'_, str> {
        match self {
            Shell::Posix => Cow::Borrowed(name),
            Shell::PowerShell => Cow::Owned(format!("${}", name.to_lowercase())),
        }
    }
}

/// One command line an agent ran, cut to `MAX_COMMAND_BYTES`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShellCommand {
    pub(crate) shell: Shell,
    text: String,
}

impl ShellCommand {
    pub(crate) fn new(shell: Shell, text: &str) -> Self {
        Self {
            shell,
            text: truncate(text).to_string(),
        }
    }
}

/// The shell variables an agent has set to a literal so far, by name.
pub(crate) type Variables = HashMap<String, String>;

/// The most distinct variable names kept; an assignment to a new name beyond it is ignored. 256 is far
/// above the handful of variables a real agent command sets, and small enough to bound the memory a
/// session holds against a crafted log that assigns endless names.
pub(crate) const MAX_VARIABLES: usize = 256;

/// The runs a command line names, in two sets.
#[derive(Default)]
pub(crate) struct RunNames {
    /// The runs it claims: `run update`, `run sync`, `pr open`, `pr sync` or `pr wait` followed by the id.
    /// `run inspect`, `run check`, `run stats` and a `run update` that only records `review` Findings claim
    /// nothing: they come from observers such as a pull request watch or a run analysis (ADR-0047, ADR-0064).
    pub(crate) claimed: HashSet<String>,
    /// The runs it drives: `run update`, `run sync`, `run advance`, `run block`, `run resume`,
    /// `run rework`, `pr open`, `pr sync` or `pr wait` followed by the id. Only commands that change the
    /// run's state count, never a read such as `run inspect` or an observer's review-only `run update`.
    pub(crate) driven: HashSet<String>,
}

/// The run ids in `ids` that a Jidoka command in `command` names, as claimed and as driven (see
/// [`RunNames`]). Only a command that runs `jidoka` counts: `grep "jidoka run update 1 "
/// notes.md`, an `echo` or the text of a here-document do not. An id is digits only. The id may be a variable
/// that an earlier command set to a literal (`R=123 && jidoka run update $R`, `export R=123`); `variables`
/// carries those across the commands of one session, in order. A value that comes from a file or another
/// command is not known here.
pub(crate) fn named_runs(
    command: &ShellCommand,
    ids: &HashSet<&str>,
    variables: &mut Variables,
) -> RunNames {
    let shell = command.shell;
    let mut found = RunNames::default();
    for segment in &segments(command) {
        let words = split_words(&segment.text);
        let words = match words.first() {
            Some(&"export") => &words[1..],
            _ => &words[..],
        };
        let assigned = words.iter().take_while(|word| is_assignment(word)).count();
        if assigned == words.len() && !words.is_empty() {
            // Only assignments: the variables hold these values for the commands after them.
            for word in words {
                if let Some((name, value)) = word.split_once('=') {
                    let value = value.trim_matches(['"', '\'']);
                    let name = shell.variable_key(name);
                    if value.contains(SUBSTITUTION) {
                        variables.remove(name.as_ref());
                    } else if variables.len() < MAX_VARIABLES
                        || variables.contains_key(name.as_ref())
                    {
                        variables.insert(name.into_owned(), value.to_string());
                    }
                }
            }
            continue;
        }
        let words = command_words(&segment.text);
        let program = words.first().map(|word| program_name(word));
        let subcommand = (words.get(1), words.get(2));
        let options = words.get(4..).map(without_redirects);
        let observer = matches!(subcommand, (Some(&"run"), Some(&"update")))
            && options.as_deref().is_some_and(is_review_only_update);
        let worker = matches!(subcommand, (Some(&"run"), Some(&"update")))
            && options.as_deref().is_some_and(is_worker_update);
        let drives = !observer
            && !worker
            && matches!(
                subcommand,
                (
                    Some(&"run"),
                    Some(&("update" | "sync" | "advance" | "block" | "resume" | "rework"))
                ) | (Some(&"pr"), Some(&("open" | "sync" | "wait")))
            );
        let claims = !observer
            && matches!(
                subcommand,
                (Some(&"run"), Some(&("update" | "sync")))
                    | (Some(&"pr"), Some(&("open" | "sync" | "wait")))
            );
        if let (Some("jidoka"), true, Some(id)) = (program, claims || drives, words.get(3)) {
            let id = id.trim_end_matches([')', '}', ';']);
            let id = match id.strip_prefix('$') {
                Some(name) => variables
                    .get(shell.variable_key(name.trim_matches(['{', '}'])).as_ref())
                    .map_or("", String::as_str),
                None => id,
            };
            if ids.contains(id) {
                if claims {
                    found.claimed.insert(id.to_string());
                }
                if drives {
                    found.driven.insert(id.to_string());
                }
            }
        }
    }
    found
}

/// The words without shell redirects (`2>&1`, `>/dev/null`, `&>file`, or a bare `>` and its target word),
/// which the shell consumes and `jidoka run update` never sees (#796).
fn without_redirects<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let mut kept = Vec::new();
    let mut words = words.iter();
    while let Some(&word) = words.next() {
        let rest = word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&');
        if rest.starts_with(['>', '<']) {
            // A bare operator (`>`, `2>`, `>>`, `<`) takes the next word as its target.
            if rest.trim_start_matches(['>', '<']).is_empty() {
                words.next();
            }
        } else {
            kept.push(word);
        }
    }
    kept
}

/// Whether the options of a `run update` parse and only record `review` Findings. Options that do not parse
/// are not review-only, so such an update still claims.
fn is_review_only_update(options: &[&str]) -> bool {
    crate::run::parse_update(options).is_ok_and(|update| update.only_review_findings())
}

/// Whether the options of a `run update` parse and only record worker progress (fixed Findings, ticket
/// statuses, reports, activity). Such an update still claims but does not drive (#776).
fn is_worker_update(options: &[&str]) -> bool {
    !options.is_empty()
        && crate::run::parse_update(options).is_ok_and(|update| update.only_worker_progress())
}

/// The run ids in `ids` that a Jidoka command in `command` claims; see [`named_runs`].
pub(crate) fn run_claims(
    command: &ShellCommand,
    ids: &HashSet<&str>,
    variables: &mut Variables,
) -> HashSet<String> {
    named_runs(command, ids, variables).claimed
}

/// The file name of a command's program word; `jidoka.exe` in any case is `jidoka`.
///
/// Both `/` and `\` separate folders, so a Windows path such as `C:\tools\jidoka.exe` counts too.
pub(crate) fn program_name(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    if name.eq_ignore_ascii_case("jidoka.exe") {
        "jidoka"
    } else {
        name
    }
}

/// One command of a shell line.
pub(crate) struct Segment {
    pub(crate) text: String,
    /// It only supports another command: it stands inside a command substitution, or after a `|` where it
    /// filters the output of the command before it. It still runs, but it is not the line's own work.
    pub(crate) plumbing: bool,
}

/// What a command substitution is replaced by in the text of its command, so that it stays one word.
pub(super) const SUBSTITUTION: char = '\u{1}';

/// How deep command substitutions are followed. Deeper text is dropped, which bounds the work.
pub(super) const MAX_SUBSTITUTION_DEPTH: usize = 4;

/// Whether `chars[i]` starts a command substitution: `$(` (but not the arithmetic `$((`) or a backtick.
fn substitution_start(chars: &[char], i: usize) -> bool {
    match chars[i] {
        '`' => true,
        '$' => chars.get(i + 1) == Some(&'(') && chars.get(i + 2) != Some(&'('),
        _ => false,
    }
}

/// The delimiter of the here-document that starts with the `<<` at `chars[i]` (`<<EOF`, `<<-EOF`,
/// `<<'EOF'`, `<<\EOF`), and the index after its word. Arithmetic such as `$((1<<2))` has no delimiter
/// word, so it starts no here-document.
fn heredoc_delimiter(chars: &[char], i: usize) -> (Option<String>, usize) {
    let mut j = i + 2;
    while chars.get(j).is_some_and(|c| matches!(c, '-' | ' ' | '\t')) {
        j += 1;
    }
    let start = j;
    while chars
        .get(j)
        .is_some_and(|c| !c.is_whitespace() && !";|&<>()".contains(*c))
    {
        j += 1;
    }
    let word: String = chars[start..j].iter().collect();
    let word = word.trim_matches(['\'', '"']).trim_start_matches('\\');
    let valid = word
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    (valid.then(|| word.to_string()), j)
}

/// The index of the last character of a here-document body: the lines after the line end at `chars[newline]`,
/// up to and including the delimiter line.
fn skip_heredoc_body(chars: &[char], newline: usize, delimiter: &str) -> usize {
    let mut line_start = newline + 1;
    while line_start < chars.len() {
        let line_end = chars[line_start..]
            .iter()
            .position(|c| *c == '\n')
            .map_or(chars.len(), |p| line_start + p);
        let line: String = chars[line_start..line_end].iter().collect();
        line_start = line_end + 1;
        if line.trim() == delimiter {
            break;
        }
    }
    line_start.saturating_sub(1)
}

/// The text inside the substitution that starts at `chars[i]`, and the index of its last character. An
/// unterminated substitution runs to the end.
fn substitution_at(chars: &[char], i: usize) -> (String, usize) {
    if chars[i] == '`' {
        let mut j = i + 1;
        while j < chars.len() && chars[j] != '`' {
            j += if chars[j] == '\\' { 2 } else { 1 };
        }
        let end = j.min(chars.len());
        return (chars[i + 1..end].iter().collect(), j.min(chars.len() - 1));
    }
    let (mut depth, mut quote, mut j) = (1usize, None::<char>, i + 2);
    let mut heredoc: Option<String> = None;
    while j < chars.len() {
        let c = chars[j];
        match quote {
            Some(open) => {
                if c == '\\' && open == '"' {
                    j += 1;
                } else if c == open {
                    quote = None;
                }
            }
            None => match c {
                '\'' | '"' => quote = Some(c),
                // A here-string, `<<<`, has no delimiter.
                '<' if chars.get(j + 1) == Some(&'<') && chars.get(j + 2) == Some(&'<') => j += 2,
                // The text of a here-document, such as a commit message, may hold quotes and parentheses.
                '<' if chars.get(j + 1) == Some(&'<') => {
                    let (delimiter, after) = heredoc_delimiter(chars, j);
                    heredoc = delimiter;
                    j = after - 1;
                }
                '\n' => {
                    if let Some(delimiter) = heredoc.take() {
                        j = skip_heredoc_body(chars, j, &delimiter);
                    }
                }
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return (chars[i + 2..j].iter().collect(), j);
                    }
                }
                _ => {}
            },
        }
        j += 1;
    }
    (chars[i + 2..].iter().collect(), chars.len() - 1)
}

/// Replaces the substitution that starts at `chars[i]` by one word in `current`, adds the commands inside it
/// to `nested` (down to `MAX_SUBSTITUTION_DEPTH`), and returns the index of its last character.
fn take_substitution(
    chars: &[char],
    i: usize,
    depth: usize,
    current: &mut String,
    nested: &mut Vec<Segment>,
) -> usize {
    let (inner, end) = substitution_at(chars, i);
    current.push(SUBSTITUTION);
    if depth < MAX_SUBSTITUTION_DEPTH {
        nested.extend(segments_at(&inner, depth + 1));
    }
    end
}

/// The commands of a command line, read in the syntax of its shell.
pub(crate) fn segments(command: &ShellCommand) -> Vec<Segment> {
    match command.shell {
        Shell::Posix => segments_at(&command.text, 0),
        Shell::PowerShell => powershell::segments(&command.text),
    }
}

/// The commands of a POSIX shell line, split at `&&`, `||`, `;`, `|` and line ends. Text inside quotes stays in
/// its command; comments, here-strings and the lines of a here-document are text, not commands. A
/// here-document delimiter may be bare, quoted or backslash-escaped. A command substitution is one word of
/// its command, and the commands inside it follow as nested segments.
fn segments_at(command: &str, depth: usize) -> Vec<Segment> {
    let mut nested: Vec<Segment> = Vec::new();
    let chars: Vec<char> = command.chars().collect();
    let mut out: Vec<Segment> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut heredoc: Option<String> = None;
    // Whether the command being read follows a `|`.
    let mut piped = false;
    let mut flush = |current: &mut String, piped: bool| {
        let part = current.trim();
        if !part.is_empty() {
            out.push(Segment {
                text: part.to_string(),
                plumbing: depth > 0 || piped,
            });
        }
        current.clear();
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if quote == Some('"') && substitution_start(&chars, i) {
            i = take_substitution(&chars, i, depth, &mut current, &mut nested);
        } else if let Some(open) = quote {
            current.push(c);
            if c == '\\' && open == '"' {
                if let Some(escaped) = next {
                    current.push(escaped);
                    i += 1;
                }
            } else if c == open {
                quote = None;
            }
        } else {
            match c {
                '\\' => {
                    current.push(c);
                    if let Some(escaped) = next {
                        current.push(escaped);
                        i += 1;
                    }
                }
                '\'' | '"' => {
                    quote = Some(c);
                    current.push(c);
                }
                '$' | '`' if substitution_start(&chars, i) => {
                    i = take_substitution(&chars, i, depth, &mut current, &mut nested);
                }
                '#' if current.chars().next_back().is_none_or(char::is_whitespace) => {
                    // A comment runs to the end of the line.
                    while chars.get(i + 1).is_some_and(|c| *c != '\n') {
                        i += 1;
                    }
                }
                '<' if next == Some('<') && chars.get(i + 2) == Some(&'<') => {
                    // A here-string, `<<<`, has no delimiter.
                    current.push_str("<<<");
                    i += 2;
                }
                '<' if next == Some('<') => {
                    let (delimiter, after) = heredoc_delimiter(&chars, i);
                    heredoc = delimiter;
                    current.push_str("<<");
                    i = after - 1;
                }
                '\n' => {
                    flush(&mut current, piped);
                    piped = false;
                    if let Some(delimiter) = heredoc.take() {
                        i = skip_heredoc_body(&chars, i, &delimiter);
                    }
                }
                ';' | '|' => {
                    flush(&mut current, piped);
                    // `||` is a separator like `;`; a single `|` pipes into the next command.
                    piped = c == '|' && next != Some('|');
                    if c == '|' && next == Some('|') {
                        i += 1;
                    }
                }
                '&' if next == Some('&') => {
                    flush(&mut current, piped);
                    piped = false;
                    i += 1;
                }
                _ => current.push(c),
            }
        }
        i += 1;
    }
    flush(&mut current, piped);
    out.extend(nested);
    out
}

pub(super) fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The most words of a command that are looked at. The program and its subcommand are at the start, so a
/// hostile command of thousands of words costs no more than a normal one.
const MAX_COMMAND_WORDS: usize = 32;

/// The words of a command, split at whitespace outside quotes; the quotes stay in the words. At most
/// `MAX_COMMAND_WORDS` are read.
fn split_words(segment: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let (mut start, mut quote) = (None::<usize>, None::<char>);
    for (at, c) in segment.char_indices() {
        match quote {
            Some(open) => {
                if c == open {
                    quote = None;
                }
            }
            None if c.is_whitespace() => {
                if let Some(from) = start.take() {
                    words.push(&segment[from..at]);
                    if words.len() >= MAX_COMMAND_WORDS {
                        return words;
                    }
                }
            }
            None => {
                start.get_or_insert(at);
                if c == '\'' || c == '"' {
                    quote = Some(c);
                }
            }
        }
    }
    if let Some(from) = start {
        words.push(&segment[from..]);
    }
    words
}

/// The words of one command without quotes, env assignments and the words that only wrap it: `sudo`,
/// `time`, `command`, `exec`, `nohup`, the shell keywords `if`, `then`, `do`, `else`, `elif`, `while` and
/// `until`, `!`, an opening parenthesis or brace, and `env` and `timeout` with their options (and, for
/// `timeout`, the duration).
pub(crate) fn command_words(segment: &str) -> Vec<&str> {
    let words: Vec<&str> = split_words(segment)
        .into_iter()
        .map(|word| {
            word.trim_matches(['"', '\''])
                .trim_start_matches(['(', '{'])
        })
        .filter(|word| !word.is_empty())
        .collect();
    const WRAPPERS: [&str; 13] = [
        "sudo", "time", "command", "exec", "nohup", "if", "then", "do", "else", "elif", "while",
        "until", "!",
    ];
    let mut start = 0;
    while let Some(word) = words.get(start) {
        if is_assignment(word) || WRAPPERS.contains(word) {
            start += 1;
        } else if *word == "env" || *word == "timeout" {
            // `env [options] [NAME=value]... <command>` and `timeout [options] <duration> <command>`
            start += 1;
            while let Some(option) = words.get(start).filter(|w| w.starts_with('-')) {
                // Options that take their value as the next word.
                start +=
                    if ["-u", "-s", "-k", "--signal", "--kill-after", "--unset"].contains(option) {
                        2
                    } else {
                        1
                    };
            }
            if *word == "timeout" {
                start += 1;
            }
        } else {
            break;
        }
    }
    words[start.min(words.len())..].to_vec()
}

/// Removes the options that come before the subcommand of a git command: `git -C <path> <subcommand>`.
pub(crate) fn skip_git_options(words: &mut Vec<&str>) {
    let skipped = words[1..]
        .chunks(2)
        .take_while(|pair| pair[0] == "-C" || pair[0] == "-c")
        .count();
    words.drain(1..(1 + 2 * skipped).min(words.len()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named_runs(command: &str, ids: &HashSet<&str>, variables: &mut Variables) -> RunNames {
        super::named_runs(&ShellCommand::new(Shell::Posix, command), ids, variables)
    }

    #[test]
    fn jidoka_exe_and_windows_paths_claim_and_drive_a_run() {
        for (command, claims) in [
            ("jidoka.exe run update 1 build running", true),
            (r"C:\tools\jidoka.exe run update 1 build running", true),
            (r#""C:\Program Files\jidoka\Jidoka.Exe" run update 1"#, true),
            ("JIDOKA.EXE run advance 1", false),
        ] {
            let named = named_runs(command, &HashSet::from(["1"]), &mut Variables::new());
            assert!(named.driven.contains("1"), "{command}");
            assert_eq!(named.claimed.contains("1"), claims, "{command}");
        }
    }

    #[test]
    fn only_worker_progress_updates_claim_without_driving() {
        let ids = HashSet::from(["1"]);
        for (command, drives) in [
            ("jidoka run update 1 --finding-status F1=fixed", false),
            (
                "jidoka run update 1 --ticket-status '#7=done' --activity x",
                false,
            ),
            ("jidoka run update 1 --ticket-report '#7' skill 'ok'", false),
            ("jidoka run update 1 --finding-status F1=dismissed:no", true),
            (
                "jidoka run update 1 --finding-status F1=fixed --summary 'x'",
                true,
            ),
            (
                "jidoka run update 1 --pr https://github.com/o/r/pull/7",
                true,
            ),
            ("jidoka run update 1 --finding-status F1=fixed 2>&1", false),
            (
                "jidoka run update 1 --finding-status F1=fixed > /dev/null",
                false,
            ),
            (
                "jidoka run update 1 --finding-status F1=fixed 2>/dev/null",
                false,
            ),
            (
                "jidoka run update 1 --finding-status F1=fixed &>out.log",
                false,
            ),
            (
                "jidoka run update 1 --pr https://github.com/o/r/pull/7 2>&1",
                true,
            ),
            (
                "jidoka run update 1 --finding-status F1=fixed --summary 'a > b'",
                true,
            ),
        ] {
            let named = named_runs(command, &ids, &mut Variables::new());
            assert!(named.claimed.contains("1"), "{command}");
            assert_eq!(named.driven.contains("1"), drives, "{command}");
        }
    }

    #[test]
    fn observer_commands_claim_no_run() {
        let ids = HashSet::from(["1"]);
        let claimed = |command: &str| named_runs(command, &ids, &mut Variables::new()).claimed;
        // `--agent-home` must be absolute on the platform the test runs on.
        let agent_home = if cfg!(windows) { "C:/h" } else { "/h" };
        let with_agent_home = format!(
            "jidoka run update 1 --finding review - Rename --session s-1234567 --agent-home copilot={agent_home}"
        );
        for command in [
            "jidoka run inspect 1",
            "jidoka run inspect 1 --json",
            "jidoka run check 1",
            "jidoka run check 1 --json",
            "jidoka run stats 1",
            "jidoka run update 1 --finding review - 'Rename it'",
            r#"jidoka run update 1 --finding review - "Rename it" --review-comment https://github.com/o/r/pull/7#discussion_r11"#,
            with_agent_home.as_str(),
        ] {
            let named = named_runs(command, &ids, &mut Variables::new());
            assert!(named.claimed.is_empty(), "{command}");
            assert!(named.driven.is_empty(), "{command}");
        }
        for command in [
            "jidoka run update 1 --activity x",
            "jidoka run update 1",
            "jidoka run update 1 --finding user - 'Log it'",
            "jidoka run update 1 --finding review - 'Rename it' --activity x",
            "jidoka run update 1 --finding review",
            "jidoka run update 1 --no-such-option",
            "jidoka run sync 1",
            "jidoka pr open 1 --title t --body-file b.md",
            "jidoka pr sync 1",
            "jidoka pr wait 1",
        ] {
            assert!(claimed(command).contains("1"), "{command}");
        }
    }
}
