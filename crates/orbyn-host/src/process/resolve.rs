use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A program ready to spawn. Windows shims resolve to their real entry point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedCommand {
    pub program: PathBuf,
    pub prefix: Vec<OsString>,
    /// The file found on PATH, before following any shim.
    pub path: PathBuf,
}

/// Resolves a bare name through PATH, or an explicit path, before a child changes cwd.
pub fn resolve(name: &str) -> Option<ResolvedCommand> {
    let search = crate::child_env::widened(std::env::var_os("PATH").as_deref());
    resolve_in(name, &search)
}

/// Resolves against one PATH, so a test can pin discovery without changing the process's.
pub fn resolve_in(name: &str, search: &std::ffi::OsStr) -> Option<ResolvedCommand> {
    let path = find_on_path(name, Some(search))?;
    shim_target(&path)
}

pub(super) fn find_on_path(name: &str, path_var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let direct = Path::new(name);
    let path = if direct.components().count() > 1 || direct.is_absolute() {
        candidates(direct).into_iter().find(|path| path.is_file())
    } else {
        std::env::split_paths(path_var?)
            .flat_map(|dir| candidates(&dir.join(name)))
            .find(|path| is_runnable(path))
    }?;
    // Keep the shim's location (including symlinks), but not its dependency on cwd.
    std::path::absolute(path).ok()
}

#[cfg(unix)]
fn candidates(base: &Path) -> Vec<PathBuf> {
    vec![base.to_path_buf()]
}

#[cfg(windows)]
fn candidates(base: &Path) -> Vec<PathBuf> {
    if base.extension().is_some() {
        return vec![base.to_path_buf()];
    }
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
    pathext
        .split(';')
        .filter(|ext| !ext.is_empty())
        .chain([".ps1"])
        .map(|ext| {
            let mut name = base.as_os_str().to_owned();
            name.push(ext);
            PathBuf::from(name)
        })
        .collect()
}

#[cfg(unix)]
fn is_runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(windows)]
fn is_runnable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(unix)]
pub(super) fn shim_target(path: &Path) -> Option<ResolvedCommand> {
    Some(ResolvedCommand {
        program: path.to_path_buf(),
        prefix: Vec::new(),
        path: path.to_path_buf(),
    })
}

/// Windows cannot `CreateProcess` a script. An npm `.cmd` shim is followed to
/// the script it wraps, so no argument ever passes through `cmd.exe` parsing;
/// a `.cmd` that cannot be followed is refused rather than quoted by hand.
#[cfg(windows)]
pub(super) fn shim_target(path: &Path) -> Option<ResolvedCommand> {
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase());
    match extension.as_deref() {
        Some("cmd" | "bat") => {
            let text = std::fs::read_to_string(path).ok()?;
            let script = match super::cmd_shim::parse_cmd_shim(&text) {
                Some(script) => path.parent()?.join(script),
                None => sibling_script(path)?,
            };
            // A payload that is not on disk cannot launch: refuse the shim, so a
            // probe reports the install unavailable instead of offering one that
            // only fails at spawn.
            if !script.is_file() {
                return None;
            }
            if script
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            {
                return Some(ResolvedCommand {
                    program: script,
                    prefix: Vec::new(),
                    path: path.to_path_buf(),
                });
            }
            let beside = path.parent()?.join("node.exe");
            let node = if beside.is_file() {
                beside
            } else {
                let search = crate::child_env::widened(std::env::var_os("PATH").as_deref());
                find_on_path("node", Some(&search))?
            };
            Some(ResolvedCommand {
                program: node,
                prefix: vec![script.into_os_string()],
                path: path.to_path_buf(),
            })
        }
        Some("ps1") => Some(ResolvedCommand {
            program: PathBuf::from("powershell.exe"),
            prefix: [
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ]
            .iter()
            .map(OsString::from)
            .chain([path.as_os_str().to_owned()])
            .collect(),
            path: path.to_path_buf(),
        }),
        _ => Some(ResolvedCommand {
            program: path.to_path_buf(),
            prefix: Vec::new(),
            path: path.to_path_buf(),
        }),
    }
}

/// A standalone installer can put its launcher beside the `.cmd` under the same name.
#[cfg(windows)]
fn sibling_script(shim: &Path) -> Option<PathBuf> {
    ["js", "cjs", "mjs"]
        .iter()
        .map(|extension| shim.with_extension(extension))
        .find(|script| script.is_file())
}
