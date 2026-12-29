//! Reading a PowerShell command line without running it, for the forms agents use to call programs. It
//! yields the same [`Segment`]s as the Bash reader, so the callers need not know the shell. A form it cannot
//! read claims nothing.
//!
//! This is not a PowerShell parser: one pass over the characters, with a stack for the subexpressions.

use super::shell_commands::{MAX_SUBSTITUTION_DEPTH, SUBSTITUTION, Segment, is_assignment};
use std::{iter::Peekable, str::Chars};

/// The words that start a statement which only holds a condition; its block is read on its own.
const KEYWORDS: [&str; 12] = [
    "if", "elseif", "else", "while", "until", "do", "for", "foreach", "switch", "try", "catch",
    "finally",
];

/// The assignment operators; only a plain `=` can give a variable a known value.
const ASSIGNMENTS: [&str; 7] = ["=", "+=", "-=", "*=", "/=", "%=", "??="];

/// The commands of a PowerShell line.
///
/// It is split at `;`, `&&`, `||`, `|`, line ends and the braces of script blocks. A subexpression is one
/// word of its command, and the commands inside it are nested segments. A literal assignment to a variable
/// becomes `name='value'`.
pub(super) fn segments(command: &str) -> Vec<Segment> {
    let command = command.replace("\r\n", "\n");
    let mut reader = Reader {
        chars: command.chars().peekable(),
        open: Vec::new(),
        current: Frame::new(None, false),
        out: Vec::new(),
    };
    while let Some(c) = reader.chars.next() {
        match reader.current.quote {
            Some(quote) => reader.quoted(c, quote),
            None => reader.bare(c),
        }
    }
    reader.flush();
    while reader.close() {
        reader.flush();
    }
    reader.out
}

/// The line itself, or one subexpression or hashtable inside it, while it is read.
struct Frame {
    /// The character that ends it; `None` for the line itself.
    closer: Option<char>,
    /// A hashtable: none of its text is read as a command.
    opaque: bool,
    /// The statement read so far.
    text: String,
    /// The quote of the string being read.
    quote: Option<char>,
    /// Whether the statement being read follows a `|`.
    piped: bool,
}

impl Frame {
    fn new(closer: Option<char>, opaque: bool) -> Self {
        Self {
            closer,
            opaque,
            text: String::new(),
            quote: None,
            piped: false,
        }
    }
}

struct Reader<'a> {
    chars: Peekable<Chars<'a>>,
    /// The frames around the current one, outermost first.
    open: Vec<Frame>,
    current: Frame,
    out: Vec<Segment>,
}

impl Reader<'_> {
    /// Reads a character inside a string. Escaped quotes are left out, so the string stays one word.
    fn quoted(&mut self, c: char, quote: char) {
        if c == quote {
            if self.chars.next_if_eq(&quote).is_none() {
                self.current.text.push(c);
                self.current.quote = None;
            }
        } else if quote == '"' && c == '`' {
            if let Some(escaped) = self.chars.next().filter(|escaped| *escaped != '"') {
                self.current.text.push(escaped);
            }
        } else if quote == '"' && c == '$' && self.chars.next_if_eq(&'(').is_some() {
            self.enter(')', self.current.opaque);
        } else {
            self.current.text.push(c);
        }
    }

    /// Reads a character outside strings.
    fn bare(&mut self, c: char) {
        match c {
            '`' => self.escaped(),
            '\'' | '"' => {
                self.current.quote = Some(c);
                self.current.text.push(c);
            }
            '@' => self.at_sign(),
            '$' if self.chars.next_if_eq(&'(').is_some() => self.enter(')', self.current.opaque),
            '$' if self.chars.next_if_eq(&'{').is_some() => self.braced_name(),
            '(' => self.enter(')', self.current.opaque),
            '{' if self.current.opaque => self.enter('}', true),
            ')' | '}' if self.current.closer == Some(c) => {
                self.flush();
                self.close();
            }
            '#' if self.at_word_start() => while self.chars.next_if(|c| *c != '\n').is_some() {},
            '<' if self.chars.next_if_eq(&'#').is_some() => self.block_comment(),
            '{' | '}' | ';' => self.separate(false),
            // A line that ends in a `|` leaves the pipe open for the next one.
            '\n' if self.current.text.trim().is_empty() => self.current.text.clear(),
            '\n' => self.separate(false),
            '|' => {
                let or = self.chars.next_if_eq(&'|').is_some();
                self.separate(!or);
            }
            '&' if self.chars.next_if_eq(&'&').is_some() => self.separate(false),
            // `*>` redirects every stream, like `&>`.
            '*' if self.chars.peek() == Some(&'>') => self.current.text.push('&'),
            _ => self.current.text.push(c),
        }
    }

    fn at_word_start(&self) -> bool {
        self.current
            .text
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace)
    }

    /// Reads what follows a backtick: a line continuation or one literal character.
    fn escaped(&mut self) {
        match self.chars.next() {
            Some('\n') => self.current.text.push(' '),
            // Quoted, so that it does not split the word.
            Some(space) if space.is_whitespace() => self.current.text.push_str("' '"),
            Some('\'' | '"') | None => {}
            Some(other) => self.current.text.push(other),
        }
    }

    /// Reads a `@(` subexpression, a `@{` hashtable, a here-string, or else a plain `@`.
    fn at_sign(&mut self) {
        if self.chars.next_if_eq(&'(').is_some() {
            self.enter(')', self.current.opaque);
        } else if self.chars.next_if_eq(&'{').is_some() {
            self.current.text.push(SUBSTITUTION);
            self.enter('}', true);
        } else if let Some(quote) = self.here_string_header() {
            self.skip_here_string(quote);
            self.current.text.push(SUBSTITUTION);
        } else {
            self.current.text.push('@');
        }
    }

    /// The quote of the here-string that starts here: a quote that ends its line.
    fn here_string_header(&mut self) -> Option<char> {
        let mut ahead = self.chars.clone();
        let quote = ahead.next().filter(|c| matches!(c, '\'' | '"'))?;
        ahead
            .find(|c| *c == '\n' || !c.is_whitespace())
            .eq(&Some('\n'))
            .then_some(quote)
    }

    /// Skips up to and including the closer, a quote and `@` at the start of a line.
    fn skip_here_string(&mut self, quote: char) {
        while let Some(c) = self.chars.next() {
            if c == '\n'
                && self.chars.next_if_eq(&quote).is_some()
                && self.chars.next_if_eq(&'@').is_some()
            {
                return;
            }
        }
    }

    fn block_comment(&mut self) {
        while let Some(c) = self.chars.next() {
            if c == '#' && self.chars.next_if_eq(&'>').is_some() {
                return;
            }
        }
    }

    /// Copies a `${name}` variable, whose braces do not separate commands.
    fn braced_name(&mut self) {
        self.current.text.push_str("${");
        for c in self.chars.by_ref() {
            self.current.text.push(c);
            if c == '}' {
                break;
            }
        }
    }

    fn enter(&mut self, closer: char, opaque: bool) {
        let frame = Frame::new(Some(closer), opaque);
        self.open.push(std::mem::replace(&mut self.current, frame));
    }

    /// Returns to the surrounding frame, in which a subexpression is one word; `false` at the line itself.
    fn close(&mut self) -> bool {
        let Some(outer) = self.open.pop() else {
            return false;
        };
        let inner = std::mem::replace(&mut self.current, outer);
        // A hashtable already left its word when it opened.
        if inner.closer == Some(')') {
            self.current.text.push(SUBSTITUTION);
        }
        true
    }

    /// Ends the statement; the next one reads the output of this one when `piped`.
    fn separate(&mut self, piped: bool) {
        self.flush();
        self.current.piped = piped;
    }

    fn flush(&mut self) {
        let depth = self.open.len();
        // Deeper subexpressions are dropped, as in the Bash reader.
        if !self.current.opaque && depth <= MAX_SUBSTITUTION_DEPTH {
            let plumbing = depth > 0 || self.current.piped;
            read_statement(self.current.text.trim(), plumbing, &mut self.out);
        }
        self.current.text.clear();
    }
}

/// Adds the segments of one statement.
///
/// They are a command, an assignment (with the command it assigns), or nothing for an expression.
fn read_statement(statement: &str, plumbing: bool, out: &mut Vec<Segment>) {
    let Some(variable) = without_type(statement).strip_prefix('$') else {
        out.extend(command(statement, plumbing));
        return;
    };
    let end = variable
        .find(|c: char| !(c.is_alphanumeric() || "_:.{}".contains(c)))
        .unwrap_or(variable.len());
    let (target, rest) = variable.split_at(end);
    let rest = rest.trim_start();
    let Some((operator, value)) = ASSIGNMENTS.iter().find_map(|operator| {
        rest.strip_prefix(operator)
            .map(|value| (*operator, value.trim()))
    }) else {
        return;
    };
    // The command runs before the variable changes. Its output goes into the variable.
    out.extend(command(value, true));
    let name = target.trim_matches(['{', '}']);
    // `$env:X` and `$a.b` are not variables a later command can name the run with.
    let assignment = match literal(value).filter(|_| operator == "=") {
        Some(value) => format!("{name}='{value}'"),
        None => format!("{name}={SUBSTITUTION}"),
    };
    if is_assignment(&assignment) {
        out.push(Segment {
            text: assignment,
            plumbing,
        });
    }
}

/// An assignment without the type of its variable: `$id = 1` for `[string]$id = 1`.
fn without_type(statement: &str) -> &str {
    statement
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
        .map(|(_, rest)| rest.trim_start())
        .filter(|rest| rest.starts_with('$'))
        .unwrap_or(statement)
}

/// The value of a quoted string without variables, quotes or subexpressions, or of digits.
fn literal(value: &str) -> Option<&str> {
    if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        return Some(value);
    }
    let inner = ['\'', '"']
        .iter()
        .find_map(|quote| value.strip_prefix(*quote)?.strip_suffix(*quote))?;
    (!inner.contains(['$', '\'', '"', SUBSTITUTION])).then_some(inner)
}

/// The segment of a command, or `None` for a statement that runs no program by itself.
fn command(statement: &str, plumbing: bool) -> Option<Segment> {
    // The call operator `&` and dot-sourcing run whatever follows, also a quoted path.
    let called = statement.strip_prefix('&').or_else(|| {
        statement
            .strip_prefix('.')
            .filter(|rest| rest.starts_with(char::is_whitespace))
    });
    let text = match called {
        Some(rest) => rest.trim_start(),
        None => {
            let first = statement.split_whitespace().next()?;
            let expression =
                first.starts_with(['$', '\'', '"', '(', '[', '@', '!', '-', SUBSTITUTION])
                    || (first.starts_with(|c: char| c.is_ascii_digit())
                        && !first.contains(char::is_alphabetic));
            let keyword = KEYWORDS
                .iter()
                .any(|keyword| first.eq_ignore_ascii_case(keyword));
            // `NAME=value program` is not PowerShell.
            if expression || keyword || is_assignment(first) {
                return None;
            }
            statement
        }
    };
    (!text.is_empty()).then(|| Segment {
        text: text.to_string(),
        plumbing,
    })
}

#[cfg(test)]
mod tests {
    use crate::usage::shell_commands::{Shell, ShellCommand, Variables, run_claims};
    use std::collections::HashSet;

    /// Whether these PowerShell commands of one session, in order, claim run 42.
    fn claims(commands: &[&str]) -> bool {
        let ids = HashSet::from(["42"]);
        let mut variables = Variables::new();
        let mut claimed = false;
        for command in commands {
            let command = ShellCommand::new(Shell::PowerShell, command);
            claimed |= !run_claims(&command, &ids, &mut variables).is_empty();
        }
        claimed
    }

    #[test]
    fn the_forms_agents_use_claim_a_run() {
        for command in [
            "jidoka run update 42",
            r#"& "C:\Program Files\jidoka\jidoka.exe" run update 42"#,
            r"& 'C:\Program Files\jidoka\Jidoka.exe' run update 42 *> $null",
            r"C:\tools\jidoka.exe run update 42",
            "$id = '42'; jidoka run update $id",
            "$Id = \"42\"\r\njidoka run update $ID",
            "[string]$id = '42'; jidoka run update $id",
            "${id} = 42; jidoka run update \"${id}\"",
            r"cd C:\repo\; jidoka run update 42",
            "git status && jidoka run update 42",
            "jidoka run update 42 | Out-Null",
            "git add .; if ($?) { jidoka run update 42 }",
            "$out = & \"C:\\x\\jidoka.exe\" run update 42",
            "$out = jidoka run update 42",
            "Write-Output \"state: $(jidoka run update 42)\"",
            "jidoka run `\n  update 42",
            "<# note #> jidoka run update 42 # 'unbalanced",
            "$h = @{ a = 'b' }; jidoka run update 42",
            "$x = @'\nit's\n'@\njidoka run update 42",
        ] {
            assert!(claims(&[command]), "{command}");
        }
        assert!(claims(&["$id = '42'", "jidoka run update $id"]));
    }

    #[test]
    fn text_and_unknown_values_claim_nothing() {
        for command in [
            "Write-Output 'jidoka run update 42'",
            "Write-Output \"a `\"; jidoka run update 42\"",
            "Write-Output 'it''s; jidoka run update 42'",
            "# jidoka run update 42",
            "<#\njidoka run update 42\n#>",
            "$body = @\"\njidoka run update 42\n\"@",
            "git commit -m @'\njidoka run update 42\n'@",
            "git commit -m @'\njidoka run update 42",
            r#""C:\x\jidoka.exe" run update 42"#,
            "$id = Get-Content id.txt; jidoka run update $id",
            "$id = '42'; $id = $other; jidoka run update $id",
            "$id = '42'; [string]$id = $other; jidoka run update $id",
            "$id = '42'; $id += '1'; jidoka run update $id",
            "$env:id = '42'; jidoka run update $id",
            "id=42; jidoka run update $id",
        ] {
            assert!(!claims(&[command]), "{command}");
        }
    }

    #[test]
    fn bash_and_powershell_variables_do_not_mix() {
        let ids = HashSet::from(["42"]);
        let mut variables = Variables::new();
        let mut claims = |shell, command| {
            let command = ShellCommand::new(shell, command);
            !run_claims(&command, &ids, &mut variables).is_empty()
        };
        assert!(!claims(Shell::Posix, "id=42"));
        assert!(!claims(Shell::PowerShell, "jidoka run update $id"));
        assert!(!claims(Shell::PowerShell, "$other = '42'"));
        assert!(!claims(Shell::Posix, "jidoka run update $other"));
    }

    #[test]
    fn hostile_nesting_is_read_without_recursion() {
        let command = "(".repeat(60_000) + "jidoka run update 42";
        assert!(!claims(&[&command]));
    }
}
