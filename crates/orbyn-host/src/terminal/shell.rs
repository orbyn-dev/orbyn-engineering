use std::path::PathBuf;

/// Exposed so transport can pick the shell for a plain terminal.
pub fn default_shell() -> PathBuf {
    #[cfg(windows)]
    {
        let found = |name: &str| crate::process::resolve(name).map(|command| command.path);
        windows_shell(found, std::env::var_os("COMSPEC"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("SHELL").map_or_else(|| "/bin/sh".into(), PathBuf::from)
    }
}

/// PowerShell if a native one is installed, then `ComSpec`. `SHELL` plays no part: Git
/// Bash exports a POSIX path there that a pseudo console cannot start.
pub fn windows_shell(
    find: impl Fn(&str) -> Option<PathBuf>,
    comspec: Option<std::ffi::OsString>,
) -> PathBuf {
    let native = |path: &PathBuf| {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("com"))
    };
    ["pwsh", "powershell"]
        .iter()
        .find_map(|name| find(name).filter(native))
        .or_else(|| comspec.map(PathBuf::from))
        .unwrap_or_else(|| "cmd.exe".into())
}

/// The shell invocation that runs one command line. Windows stays on `cmd /C`, whose
/// rules a project's scripts are written for, whatever a terminal opens in.
///
/// On Windows a command that is only a quoted program path plus plain arguments (the
/// ordinary `"C:\Program Files\tool.exe" --flag` of a script) is returned as that program and
/// its argv, with no shell: the spawn layer re-quotes a `cmd /C` argument as `\"`, which
/// `cmd` does not unescape, so the quoted path could not start (#1847).
pub fn shell_command(command: &str) -> (PathBuf, Vec<std::ffi::OsString>) {
    #[cfg(windows)]
    let (shell, args) = match plain_quoted_invocation(command) {
        Some((program, args)) => (
            PathBuf::from(program),
            args.into_iter().map(Into::into).collect(),
        ),
        None => (
            std::env::var_os("COMSPEC").map_or_else(|| "cmd.exe".into(), PathBuf::from),
            vec!["/C".into(), command.into()],
        ),
    };
    #[cfg(not(windows))]
    let (shell, args) = (default_shell(), vec!["-lc".into(), command.into()]);
    (shell, args)
}

/// Splits a Windows command line that starts with a quoted `.exe`/`.com` path into the program
/// and its arguments, reading quotes as `cmd` does (they group, there is no backslash escape).
/// `None` when the line needs a shell: it does not start with a quoted program, the program is
/// a script, or any `cmd` operator or `%` expansion appears (`& | < > ^ ( ) %`), so the line
/// keeps its `cmd /C` meaning.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn plain_quoted_invocation(command: &str) -> Option<(String, Vec<String>)> {
    let line = command.trim();
    let rest = line.strip_prefix('"')?;
    let end = rest.find('"')?;
    let program = &rest[..end];
    let native = std::path::Path::new(program)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("com"));
    if program.is_empty() || !native || program.chars().any(|c| matches!(c, '%' | '\n' | '\r')) {
        return None;
    }
    let tail = &rest[end + 1..];
    if tail
        .chars()
        .any(|c| "&|<>^()%".contains(c) || c == '\n' || c == '\r')
    {
        return None;
    }
    // A program glued to its first argument (`"a.exe"b`) is not a plain invocation.
    if tail.chars().next().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let mut args = Vec::new();
    let (mut current, mut quoted, mut open) = (String::new(), false, false);
    for c in tail.chars() {
        match c {
            '"' => {
                open = !open;
                quoted = true;
            }
            c if c.is_whitespace() && !open => {
                if quoted || !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                    quoted = false;
                }
            }
            c => current.push(c),
        }
    }
    if open {
        return None;
    }
    if quoted || !current.is_empty() {
        args.push(current);
    }
    Some((program.to_string(), args))
}

/// The shell invocation for a library workflow run (docs/execution-profiles-and-library.md): a fixed
/// `/bin/sh -lc` on macOS and Linux, never the person's `$SHELL`. The run's values are quoted for a
/// POSIX shell, so a non-POSIX login shell would read them under another grammar; the shell is the
/// app's choice for these runs, as it is not a terminal the person opened. Windows keeps `cmd /C`.
pub fn library_shell_command(command: &str) -> (PathBuf, Vec<std::ffi::OsString>) {
    #[cfg(windows)]
    {
        shell_command(command)
    }
    #[cfg(not(windows))]
    {
        ("/bin/sh".into(), vec!["-lc".into(), command.into()])
    }
}
