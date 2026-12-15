//! Credential folders the escape-check proof may not read.
//!
//! Shared between macOS and Linux: both resolve `HOME` and the OS user database's own
//! home folder, follow symlinks inside each credential folder up to a fixed bound, and fail
//! closed whenever any home does not resolve or a folder exceeds the traversal bound.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use orbyn_util::error::{CoreError, Result};

/// The credential folders under a home directory, relative to it. Toolchain folders
/// (`~/.cargo`, `~/.rustup`, npm's) are intentionally omitted so verification commands can use them.
#[cfg(target_os = "macos")]
const SECRET_FOLDERS: [&str; 8] = [
    ".ssh",
    ".aws",
    ".gnupg",
    ".config/gh",
    ".netrc",
    ".docker",
    ".kube",
    "Library/Keychains",
];

/// The credential folders under a home directory on Linux, relative to it.
#[cfg(target_os = "linux")]
const SECRET_FOLDERS: [&str; 9] = [
    ".ssh",
    ".aws",
    ".gnupg",
    ".config/gh",
    ".netrc",
    ".docker",
    ".kube",
    ".local/share/keyrings",
    ".config/gcloud",
];

/// Credential folders the escape-check proof may not read.
///
/// Under each home (`HOME`, and the account's own home from the user database when it differs,
/// since the service may start with another `HOME`), a folder is collected as written, under the
/// home's real path, at its own real path when it is a symlink, and at the real path of every
/// symlink inside it. Fails closed: an unset, empty, or relative `HOME`, or an unresolvable
/// home, is an error rather than an empty list.
pub(super) fn proof_secrets(
    home: Option<OsString>,
    account_home: Option<PathBuf>,
) -> Result<Vec<PathBuf>> {
    let refuse = |why: &str| {
        CoreError::EngineUnavailable(format!(
            "The check cannot be restricted from the credential folders: {why}."
        ))
    };
    let home = home
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| refuse("HOME is not set"))?;
    if !home.is_absolute() {
        return Err(refuse("HOME is not an absolute path"));
    }
    let account = account_home
        .filter(|path| path.is_absolute())
        .ok_or_else(|| refuse("the account's home folder is unknown"))?;
    let mut found: Vec<PathBuf> = Vec::new();
    for base in [home, account] {
        let real_base = std::fs::canonicalize(&base)
            .map_err(|_| refuse(&format!("{} does not resolve", base.display())))?;
        for part in SECRET_FOLDERS {
            for named in [base.join(part), real_base.join(part)] {
                let resolved = std::fs::canonicalize(&named).ok();
                for path in std::iter::once(named).chain(resolved.clone()) {
                    push_unique(&mut found, path);
                }
                if let Some(real) = resolved {
                    let targets = linked_targets(&real, &real_base).ok_or_else(|| {
                        refuse("a credential folder holds too many entries to check its links")
                    })?;
                    for target in targets {
                        push_unique(&mut found, target);
                    }
                }
            }
        }
    }
    Ok(found)
}

fn push_unique(found: &mut Vec<PathBuf>, path: PathBuf) {
    if !found.contains(&path) {
        found.push(path);
    }
}

/// The real path of each symlink found inside `folder`, omitting targets equal to or holding the
/// home itself. Returns `None` when the folder exceeds the depth or entry bound so the caller
/// fails closed.
fn linked_targets(folder: &Path, home: &Path) -> Option<Vec<PathBuf>> {
    const DEPTH: usize = 8;
    const ENTRIES: usize = 2000;
    let mut targets = Vec::new();
    let mut seen = 0;
    let mut pending = vec![(folder.to_path_buf(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > ENTRIES {
                return None;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                if let Ok(real) = std::fs::canonicalize(&path)
                    && !home.starts_with(&real)
                {
                    targets.push(real);
                }
            } else if kind.is_dir() {
                if depth + 1 >= DEPTH {
                    return None;
                }
                pending.push((path, depth + 1));
            }
        }
    }
    Some(targets)
}

/// The account's home folder from the user database (not the environment).
pub(super) fn account_home() -> Option<PathBuf> {
    orbyn_util::util::account_home()
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_util::testing::TempDir;

    #[test]
    fn unset_empty_relative_or_missing_home_fails_closed() {
        let dir = TempDir::new();
        let here = Some(dir.path().to_path_buf());
        for home in [None, Some(OsString::new()), Some("relative".into())] {
            assert!(proof_secrets(home, here.clone()).is_err());
        }
        let missing = dir.path().join("missing");
        assert!(proof_secrets(Some(missing.clone().into_os_string()), here.clone()).is_err());
        let home = Some(dir.path().as_os_str().to_owned());
        assert!(proof_secrets(home.clone(), None).is_err());
        assert!(proof_secrets(home.clone(), Some(missing)).is_err());
        assert!(proof_secrets(home, here).is_ok());
    }

    #[test]
    fn a_credential_folder_too_big_to_check_fails_closed() {
        let dir = TempDir::new();
        let home = dir.path().join("home");
        std::fs::create_dir_all(home.join(".kube")).unwrap();
        for index in 0..2001 {
            std::fs::write(home.join(".kube").join(format!("c{index}")), "").unwrap();
        }
        let home = Some(home.into_os_string());
        let here = Some(dir.path().to_path_buf());
        assert!(proof_secrets(home, here).is_err());
    }
}
