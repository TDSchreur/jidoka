use std::{env, fs, path::Path, process::Command};

fn files(root: &Path, dir: &Path, output: &mut Vec<String>) {
    for entry in fs::read_dir(dir).expect("read bundled skills") {
        let path = entry.expect("skill entry").path();
        if path.is_dir() {
            files(root, &path, output);
        } else if path.is_file() {
            let relative = path
                .strip_prefix(root)
                .expect("skill path inside its root")
                .to_string_lossy()
                .replace('\\', "/");
            let absolute = fs::canonicalize(&path).expect("skill path");
            output.push(format!(
                "({relative:?}, include_bytes!({:?}).as_slice()),",
                absolute.to_string_lossy()
            ));
        }
    }
}

/// Runs git and returns its trimmed output, or `None` when git or the repository is unavailable.
fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    Some(text.trim().to_string()).filter(|text| !text.is_empty())
}

/// Records what the binary was built from: official releases set `JIDOKA_RELEASE=1`;
/// every other build is identified by its commit, when git can tell.
fn build_identity() {
    println!("cargo:rerun-if-env-changed=JIDOKA_RELEASE");
    if let Some(head) = git(&["rev-parse", "--git-path", "HEAD"]) {
        println!("cargo:rerun-if-changed={head}");
    }
    if let Some(branch_ref) = git(&["symbolic-ref", "-q", "HEAD"])
        .and_then(|branch| git(&["rev-parse", "--git-path", &branch]))
    {
        println!("cargo:rerun-if-changed={branch_ref}");
    }
    let commit = git(&["rev-parse", "--short=7", "HEAD"])
        .filter(|commit| commit.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .unwrap_or_default();
    let release = env::var("JIDOKA_RELEASE").is_ok_and(|value| value == "1");
    println!("cargo:rustc-env=JIDOKA_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=JIDOKA_BUILD_RELEASE={release}");
}

/// Standard application manifest: runs as the invoking user and targets Windows 10 and 11.
#[cfg(windows)]
const WINDOWS_MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>"#;

/// Gives the Windows executable product and version information. Unsigned executables
/// without it are more likely to be flagged by antivirus heuristics.
#[cfg(windows)]
fn windows_version_info() {
    if env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set("ProductName", "Jidoka")
            .set("FileDescription", "Jidoka command line and dashboard")
            .set("OriginalFilename", "jidoka.exe")
            .set("InternalName", "jidoka")
            .set("CompanyName", "T.D. Schreur")
            .set("LegalCopyright", "Copyright (c) 2026 T.D. Schreur")
            .set_manifest(WINDOWS_MANIFEST);
        resource
            .compile()
            .expect("embed Windows version information");
    }
}

#[cfg(not(windows))]
fn windows_version_info() {}

fn main() {
    build_identity();
    windows_version_info();
    println!("cargo:rerun-if-changed=skills");
    println!("cargo:rerun-if-changed=.agents/skills");
    println!("cargo:rerun-if-changed=third-party");
    println!("cargo:rerun-if-changed=stages");
    let mut output = Vec::new();
    for name in [
        "jidoka-grill-with-docs",
        "jidoka-grilling",
        "jidoka-domain-modeling",
        "jidoka-codebase-design",
        "jidoka-improve-architecture",
        "jidoka-to-spec",
        "jidoka-to-tickets",
        "jidoka-implement",
        "jidoka-implement-fast",
        "jidoka-implement-balanced",
        "jidoka-tdd",
        "jidoka-code-review",
        "jidoka-security-review",
        "jidoka-compat-review",
        "jidoka-pr",
        "jidoka-run-report",
        "jidoka-retro",
        "jidoka-setup",
        "jidoka-awesome-copilot",
        "jidoka-setup-knowledge-repo",
        "jidoka-cross-repo-change",
        "jidoka-work-through-plan",
        "jidoka-pr-watch",
        "jidoka-pr-review",
    ] {
        files(
            Path::new("skills"),
            &Path::new("skills").join(name),
            &mut output,
        );
    }
    for name in [
        "jidoka",
        "jidoka-full",
        "jidoka-fast",
        "jidoka-balanced",
        "jidoka-procedures",
        "jidoka-triage",
    ] {
        files(
            Path::new(".agents/skills"),
            &Path::new(".agents/skills").join(name),
            &mut output,
        );
    }
    for name in ["mattpocock-skills-LICENSE", "awesome-copilot-LICENSE"] {
        let path =
            fs::canonicalize(Path::new("third-party").join(name)).expect("third-party skill path");
        output.push(format!(
            "({:?}, include_bytes!({:?}).as_slice()),",
            format!("licenses/{name}"),
            path.to_string_lossy()
        ));
    }
    output.sort();
    let mut stage_output = Vec::new();
    files(Path::new("stages"), Path::new("stages"), &mut stage_output);
    stage_output.sort();
    let stage_dest = Path::new(&env::var_os("OUT_DIR").expect("OUT_DIR is set by cargo"))
        .join("stage_chunks.rs");
    fs::write(
        stage_dest,
        format!(
            "pub(crate) static STAGE_CHUNKS: &[(&str, &[u8])] = &[\n{}\n];",
            stage_output.join("\n")
        ),
    )
    .expect("write stage chunks");
    let dest = Path::new(&env::var_os("OUT_DIR").expect("OUT_DIR is set by cargo"))
        .join("bundled_skills.rs");
    fs::write(
        dest,
        format!(
            "static BUNDLED: &[(&str, &[u8])] = &[\n{}\n];",
            output.join("\n")
        ),
    )
    .expect("write bundled skills");
}
