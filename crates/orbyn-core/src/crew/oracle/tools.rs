//! The mutation tool of a project's language, and whether the project has it (slice 4m, #2745).
//!
//! Crew runs a tool that is installed in the project and never installs one for you. A language with no tool, or a
//! tool that is not installed, makes the gate Not measured / "Oracle tool not installed": never a pass, never a zero,
//! and the key stays labelled not validated until a person installs the tool and the gate runs.

use std::path::{Path, PathBuf};

/// Neutral status message shown whenever a configured oracle tool or second engine is missing.
pub const NOT_INSTALLED_MESSAGE: &str = "Oracle tool not installed";

/// A project language the gate can name. `Other` is every language Crew has no tool for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Rust,
    TypeScript,
    Python,
    /// Any other language: no tool Crew supports yet, so the gate makes no mutant.
    Other,
}

/// Why the gate makes no mutant. None of these is a pass, and none is a zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoGate {
    /// No tool Crew supports for the language ("No tool Crew supports yet").
    Unsupported,
    /// The language has a tool and the project does not have it installed. Crew never installs one.
    NotInstalled,
    /// The tool ran and made no mutant, so there is nothing to run the key against.
    NoMutant,
}

/// The tool the gate will run, and the version the project reports for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    /// The tool's own name (`Stryker`, `cargo-mutants`).
    pub name: &'static str,
    /// The version the project has, as its own check reported it.
    pub version: String,
}

/// The mutation tool of a language, or `None` for a language Crew has no tool for.
pub fn tool_for(language: Language) -> Option<&'static str> {
    match language {
        Language::Rust => Some("cargo-mutants"),
        Language::TypeScript => Some("Stryker"),
        Language::Python => Some("mutmut"),
        Language::Other => None,
    }
}

/// The tool the gate will run, or why it will make no mutant. `installed` is the version the project's own check found,
/// `None` when it is not installed there; nothing here installs it.
pub fn ready(language: Language, installed: Option<&str>) -> Result<Tool, NoGate> {
    match (tool_for(language), installed) {
        (None, _) => Err(NoGate::Unsupported),
        (Some(_), None) => Err(NoGate::NotInstalled),
        (Some(name), Some(version)) => Ok(Tool {
            name,
            version: version.to_owned(),
        }),
    }
}

/// Human label for a [`Language`].
pub fn language_name(language: Language) -> &'static str {
    match language {
        Language::Rust => "Rust",
        Language::TypeScript => "TypeScript",
        Language::Python => "Python",
        Language::Other => "Other",
    }
}

/// Setup hint shown beside [`NOT_INSTALLED_MESSAGE`] when a language's mutation tool is missing.
pub fn setup_hint_for(language: Language) -> Option<&'static str> {
    match language {
        Language::Rust => Some("cargo install cargo-mutants"),
        Language::TypeScript => Some("npm install --save-dev @stryker-mutator/core"),
        Language::Python => Some("pip install mutmut"),
        Language::Other => None,
    }
}

/// Binary name searched on PATH or in project-local tool directories for a [`Language`].
pub fn binary_for(language: Language) -> Option<&'static str> {
    match language {
        Language::Rust => Some("cargo-mutants"),
        Language::TypeScript => Some("stryker"),
        Language::Python => Some("mutmut"),
        Language::Other => None,
    }
}

/// Detects the languages present in `project_root` from its top-level manifest files.
/// Never reads file contents or executes project scripts.
pub fn detect_languages(project_root: &Path) -> Vec<Language> {
    let mut found = Vec::new();
    if project_root.join("Cargo.toml").is_file() {
        found.push(Language::Rust);
    }
    if project_root.join("package.json").is_file() || project_root.join("tsconfig.json").is_file() {
        found.push(Language::TypeScript);
    }
    if project_root.join("pyproject.toml").is_file()
        || project_root.join("setup.py").is_file()
        || project_root.join("requirements.txt").is_file()
    {
        found.push(Language::Python);
    }
    if found.is_empty() {
        found.push(Language::Other);
    }
    found
}

const PROBE_OUTPUT_CAP: usize = 64 * 1024;

/// Validates and splits a configured mutation/property runner command into `(program, args)`.
/// Refuses empty strings, control characters, quotes, backslashes, shell metacharacters, and paths.
pub fn parse_tool_command(command: &str) -> Result<(String, Vec<String>), String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err("the oracle command must not be empty".to_owned());
    }
    if trimmed.len() > 256 {
        return Err("the oracle command must be at most 256 characters".to_owned());
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || (c.is_whitespace() && c != ' ')
            || matches!(
                c,
                ';' | '&'
                    | '|'
                    | '`'
                    | '$'
                    | '<'
                    | '>'
                    | '('
                    | ')'
                    | '{'
                    | '}'
                    | '*'
                    | '?'
                    | '\''
                    | '"'
                    | '\\'
                    | '~'
                    | '!'
                    | '#'
            )
    }) {
        return Err("the oracle command contains unsupported shell characters".to_owned());
    }
    let mut parts = trimmed.split(' ').filter(|part| !part.is_empty());
    let Some(program) = parts.next() else {
        return Err("the oracle command must name a program".to_owned());
    };
    if program.contains('/')
        || program.contains('\\')
        || program == "."
        || program == ".."
        || Path::new(program).is_absolute()
        || Path::new(program).components().count() != 1
    {
        return Err("the oracle command must name a binary without a path".to_owned());
    }
    let args = parts.map(str::to_owned).collect();
    Ok((program.to_owned(), args))
}

#[cfg(unix)]
fn is_runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_runnable(path: &Path) -> bool {
    path.is_file()
}

fn candidate_names(program: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        if Path::new(program).extension().is_some() {
            return vec![program.to_owned()];
        }
        vec![
            format!("{program}.exe"),
            format!("{program}.cmd"),
            format!("{program}.bat"),
            program.to_owned(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec![program.to_owned()]
    }
}

/// Finds a bare executable `program` in project-local tool directories (`node_modules/.bin`, `.venv`)
/// or on `PATH`. Returns `None` when not installed or when `program` contains any path component;
/// never starts a shell and never installs anything.
pub fn find_binary(program: &str, project_root: Option<&Path>) -> Option<PathBuf> {
    if program.is_empty()
        || program.contains('/')
        || program.contains('\\')
        || program == "."
        || program == ".."
    {
        return None;
    }
    let p = Path::new(program);
    if p.is_absolute() || p.components().count() != 1 {
        return None;
    }
    let names = candidate_names(program);
    if let Some(root) = project_root {
        let local_dirs = [
            root.join("node_modules").join(".bin"),
            root.join(".venv").join("bin"),
            root.join(".venv").join("Scripts"),
        ];
        for dir in local_dirs {
            for name in &names {
                let candidate = dir.join(name);
                if is_runnable(&candidate) {
                    return Some(candidate);
                }
            }
        }
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in &names {
            let candidate = dir.join(name);
            if is_runnable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Probes whether `program` is installed and reads its `--version` line if available,
/// executing directly with [`crate::host::child_env::for_tool`], `stdin(null)`, and capped output.
pub async fn probe_binary_version(program: &str, project_root: Option<&Path>) -> Option<String> {
    let resolved = find_binary(program, project_root)?;
    let mut cmd = tokio::process::Command::new(&resolved);
    cmd.arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if let Some(root) = project_root.filter(|root| root.is_dir()) {
        cmd.current_dir(root);
    }
    crate::host::child_env::for_tool(cmd.as_std_mut());
    let child = crate::host::process::ManagedChild::spawn(cmd).ok()?;
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        child.output_capped(PROBE_OUTPUT_CAP, PROBE_OUTPUT_CAP),
    )
    .await
    .ok()?
    .ok()?;
    if output.status.success() {
        let raw = String::from_utf8_lossy(&output.stdout);
        let first = raw.lines().next().unwrap_or("").trim();
        if !first.is_empty() {
            return Some(first.chars().take(64).collect());
        }
    }
    Some("installed".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_language_has_its_own_tool() {
        assert_eq!(tool_for(Language::Rust), Some("cargo-mutants"));
        assert_eq!(tool_for(Language::TypeScript), Some("Stryker"));
        assert_eq!(tool_for(Language::Python), Some("mutmut"));
    }

    #[test]
    fn any_other_language_has_no_tool_and_is_not_measured() {
        assert_eq!(tool_for(Language::Other), None);
        assert_eq!(
            ready(Language::Other, Some("1.0")),
            Err(NoGate::Unsupported)
        );
        assert_eq!(ready(Language::Other, None), Err(NoGate::Unsupported));
    }

    #[test]
    fn a_tool_the_project_does_not_have_is_not_measured() {
        assert_eq!(ready(Language::Rust, None), Err(NoGate::NotInstalled));
        assert_eq!(ready(Language::TypeScript, None), Err(NoGate::NotInstalled));
    }

    #[test]
    fn an_installed_tool_runs_with_its_own_version() {
        assert_eq!(
            ready(Language::TypeScript, Some("8.6")),
            Ok(Tool {
                name: "Stryker",
                version: "8.6".to_owned()
            })
        );
    }

    #[test]
    fn a_language_with_no_tool_never_reads_as_installed() {
        // The gate cannot run on a version it does not have a tool for: the answer is the language, never the version.
        assert_eq!(
            ready(Language::Other, Some("9.9")),
            Err(NoGate::Unsupported)
        );
    }

    #[test]
    fn parse_tool_command_rejects_quotes_backslashes_and_paths() {
        assert_eq!(
            parse_tool_command("pytest -q --maxfail=1"),
            Ok((
                "pytest".to_owned(),
                vec!["-q".to_owned(), "--maxfail=1".to_owned()]
            ))
        );
        for bad in [
            "",
            "   ",
            "pytest 'test'",
            "pytest \"test\"",
            r"pytest foo\bar",
            "pytest\necho hi",
            "/bin/sh -c true",
            "./script.sh",
            "../evil/tool",
            "bin/tool",
            ".",
            "..",
            "pytest; rm -rf /",
        ] {
            assert!(
                parse_tool_command(bad).is_err(),
                "expected refusal for {bad:?}"
            );
        }
        assert!(find_binary("/bin/sh", None).is_none());
        assert!(find_binary("./tool", None).is_none());
        assert!(find_binary("../tool", None).is_none());
    }
}
