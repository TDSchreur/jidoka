//! Keeps entries in an ignore file, such as a clone's `.git/info/exclude`.

use std::{fs, io, path::Path};

/// The form of a `.gitignore` line that decides what it ignores, or `None` for a blank line, a comment or a negation.
fn ignored_name(line: &str) -> Option<&str> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
        return None;
    }
    Some(line.trim_start_matches('/').trim_end_matches('/'))
}

/// Appends the `entries` that the ignore file at `path` does not list yet (`.jidoka`, `/.jidoka` and `.jidoka/`
/// count alike), creating the file and its folder when absent. Returns the entries it added.
pub(crate) fn ensure_ignored(path: &Path, entries: &[&str]) -> io::Result<Vec<String>> {
    // A symlink must not redirect the write to a file somewhere else.
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(io::Error::other(
            "the ignore file is a symlink, so it was left alone",
        ));
    }
    let mut content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let missing: Vec<String> = entries
        .iter()
        .filter(|entry| {
            let wanted = entry.trim_matches('/');
            !content
                .lines()
                .any(|line| ignored_name(line) == Some(wanted))
        })
        .map(|entry| entry.to_string())
        .collect();
    if missing.is_empty() {
        return Ok(missing);
    }
    let newline = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    if !content.is_empty() && !content.ends_with('\n') {
        content.push_str(newline);
    }
    for entry in &missing {
        content.push_str(entry);
        content.push_str(newline);
    }
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, content)?;
    Ok(missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRIES: [&str; 2] = ["a/", "b/"];

    fn ignore_file(dir: &Path) -> std::path::PathBuf {
        dir.join("info").join("exclude")
    }

    fn read(dir: &Path) -> String {
        fs::read_to_string(ignore_file(dir)).unwrap()
    }

    #[test]
    fn only_the_missing_entry_is_added() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("info")).unwrap();
        fs::write(ignore_file(dir.path()), "x\na/\n").unwrap();
        assert_eq!(
            ensure_ignored(&ignore_file(dir.path()), &ENTRIES).unwrap(),
            ["b/"]
        );
        assert_eq!(read(dir.path()), "x\na/\nb/\n");
    }

    #[test]
    fn spelling_variants_count_as_present_and_leave_the_file_alone() {
        for text in ["a\nb\n", "/a\n/b/\n", "/a/\n  b/  \n"] {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir_all(dir.path().join("info")).unwrap();
            fs::write(ignore_file(dir.path()), text).unwrap();
            assert!(
                ensure_ignored(&ignore_file(dir.path()), &ENTRIES)
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(read(dir.path()), text);
        }
    }

    // Creating symlinks on Windows needs a privilege that CI and users often lack, so this runs on Unix only.
    #[test]
    fn calling_it_twice_adds_nothing_the_second_time() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            ensure_ignored(&ignore_file(dir.path()), &ENTRIES)
                .unwrap()
                .len(),
            2
        );
        assert!(
            ensure_ignored(&ignore_file(dir.path()), &ENTRIES)
                .unwrap()
                .is_empty()
        );
        assert_eq!(read(dir.path()), "a/\nb/\n");
    }
}
