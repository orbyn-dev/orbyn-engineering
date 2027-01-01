//! The data folder's private files: the account key-store marker, the sealed
//! snapshot, Harness credentials and the local service token. `WriteScope` refuses them for writes
//! and checkout reads. The approval gate also refuses an action whose text
//! names one; that text check is best effort and is not a boundary.

use std::path::Path;

pub use crate::util::primitives::run_types::is_protected;
use crate::util::primitives::run_types::{
    PROTECTED_SERVICE_FILE, fold_path, is_protected_name, resolve_existing,
};

#[cfg(windows)]
const SEPARATORS: [char; 2] = ['/', '\\'];
#[cfg(not(windows))]
const SEPARATORS: [char; 1] = ['/'];

fn without_trailing_separator(path: &str) -> &str {
    #[cfg(windows)]
    {
        path.trim_end_matches(['/', '\\'])
    }
    #[cfg(not(windows))]
    {
        path.trim_end_matches('/')
    }
}

/// True when `text` appears to name one of `data_dir`'s protected files.
///
/// This is a best-effort text check, not a boundary. It catches the data
/// folder's path followed by a protected name, `service.json` together with the
/// data folder's path, and the bare account file names; an indirect spelling
/// (a shell variable, a built path) still gets past it.
pub fn names_protected(data_dir: &Path, text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let data_dir = resolve_existing(data_dir).unwrap_or_else(|| data_dir.to_path_buf());
    let text = fold_path(text);
    let data_dir = fold_path(data_dir.to_string_lossy().as_ref());
    names_protected_file(&data_dir, &text)
        || (text.contains(PROTECTED_SERVICE_FILE) && text.contains(&data_dir))
        || names_bare_account_file(&text)
}

/// The data folder's path followed by a separator and a protected file name.
fn names_protected_file(data_dir: &str, text: &str) -> bool {
    let trimmed = without_trailing_separator(data_dir);
    let directory = if trimmed.is_empty() {
        data_dir
    } else {
        trimmed
    };
    for separator in SEPARATORS {
        let prefix = format!("{directory}{separator}");
        let mut from = 0;
        while let Some(at) = text.get(from..).and_then(|rest| rest.find(&prefix)) {
            let name_at = from + at + prefix.len();
            let name = text
                .get(name_at..)
                .map(name_before_boundary)
                .unwrap_or_default();
            if name == "harness" || is_protected_name(name) {
                return true;
            }
            from = name_at;
        }
    }
    false
}

/// A bare `account-keys-<profile>.store` or `account-snapshot-<profile>.sealed`.
fn names_bare_account_file(text: &str) -> bool {
    for prefix in ["account-keys-", "account-snapshot-"] {
        let mut from = 0;
        while let Some(at) = text.get(from..).and_then(|rest| rest.find(prefix)) {
            let start = from + at + prefix.len();
            let name = text
                .get(start..)
                .map(name_before_boundary)
                .unwrap_or_default();
            let profile = name
                .strip_suffix(".store")
                .or_else(|| name.strip_suffix(".sealed"));
            if profile.is_some_and(|profile| !profile.is_empty()) {
                return true;
            }
            from = start;
        }
    }
    false
}

/// The file name at the start of `text`, up to the first character that ends a
/// name in a path, a quoted string or a shell command.
fn name_before_boundary(text: &str) -> &str {
    let end = text.find(boundary).unwrap_or(text.len());
    &text[..end]
}

fn boundary(character: char) -> bool {
    character.is_whitespace()
        || matches!(
            character,
            '/' | '\\'
                | '"'
                | '\''
                | '`'
                | '<'
                | '>'
                | '|'
                | ';'
                | ','
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | ':'
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;
    use std::path::PathBuf;

    fn data_dir() -> (TempDir, PathBuf) {
        let dir = TempDir::new();
        let data = dir.path().join("data");
        std::fs::create_dir(&data).unwrap();
        (dir, data)
    }

    #[test]
    fn planner_files_are_protected() {
        let (_dir, data) = data_dir();
        for name in ["planner-link.json", "planner-token.json"] {
            assert!(is_protected(&data, &data.join(name)));
            assert!(names_protected(&data, &data.join(name).to_string_lossy()));
        }
    }

    #[test]
    fn harness_store_is_private_only_under_the_service_data_root() {
        let (dir, data) = data_dir();
        std::fs::create_dir(data.join("workspace")).unwrap();
        for relative in [
            "harness",
            "harness/auth.json",
            "workspace/../harness/./auth.lock",
            "harness/pending/.auth.tmp",
        ] {
            assert!(is_protected(&data, &data.join(relative)), "{relative}");
        }
        let data_path = crate::util::canonicalize(&data).unwrap();
        assert!(names_protected(
            &data,
            &format!("cat {}/harness/auth.json", data_path.display())
        ));
        for ordinary in [
            dir.path().join("harness/auth.json"),
            data.join("workspace/harness/auth.json"),
            data.join("harness-tools/auth.json"),
        ] {
            assert!(!is_protected(&data, &ordinary));
            assert!(!names_protected(
                &data,
                &format!("cat {}", ordinary.display())
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn harness_store_is_private_through_file_and_directory_aliases() {
        use std::os::unix::fs::symlink;

        let (dir, data) = data_dir();
        let private = data.join("harness");
        std::fs::create_dir(&private).unwrap();
        std::fs::write(private.join("auth.json"), "fixture").unwrap();
        symlink(&private, dir.path().join("alias")).unwrap();
        symlink(private.join("auth.json"), dir.path().join("notes.txt")).unwrap();
        for path in [
            "notes.txt",
            "alias/auth.json",
            "alias/pending.tmp",
            "alias/../harness/auth.json",
        ] {
            assert!(is_protected(&data, &dir.path().join(path)), "{path}");
        }
    }

    #[test]
    fn direct_account_and_service_files_are_protected() {
        let (_dir, data) = data_dir();
        for name in [
            "account-keys-default.store",
            "account-snapshot-default.sealed",
            "account-other.store",
            "account-other.sealed",
            "crew-signing.key",
            "service.json",
        ] {
            assert!(is_protected(&data, &data.join(name)), "{name}");
        }
        assert!(is_protected(&data, &data.join("account-keys-new.store")));
        std::fs::create_dir_all(data.join("workspace")).unwrap();
        assert!(is_protected(
            &data,
            &data.join("workspace/../account-keys-default.store")
        ));
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn protected_names_fold_case_on_macos_and_windows() {
        let (_dir, data) = data_dir();
        assert!(is_protected(
            &data,
            &data.join("ACCOUNT-KEYS-DEFAULT.STORE")
        ));
        assert!(is_protected(&data, &data.join("SERVICE.JSON")));
        assert!(is_protected(&data, &data.join("HARNESS/Auth.json")));
        assert!(is_protected(&data, &data.join("CREW-SIGNING.KEY")));
        assert!(names_protected(
            &data,
            &format!("cat {}/ACCOUNT-KEYS-DEFAULT.STORE", data.to_string_lossy())
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_protected_file_is_protected() {
        let (dir, data) = data_dir();
        let target = data.join("account-keys-default.store");
        std::fs::write(&target, b"key store marker").unwrap();
        let link = dir.path().join("keys-link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(is_protected(&data, &link));
        let inside = data.join("keys-link");
        std::os::unix::fs::symlink(&target, &inside).unwrap();
        assert!(is_protected(&data, &inside));
    }

    #[test]
    fn nested_files_and_neighbours_are_not_protected() {
        let (_dir, data) = data_dir();
        let nested = data.join("workspace/repo/p");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("account-keys-x.store"), b"nested").unwrap();
        assert!(!is_protected(&data, &nested.join("account-keys-x.store")));
        assert!(!is_protected(&data, &data.join("accounts.txt")));
        assert!(!is_protected(&data, &data.join("orbyn.sqlite3")));
    }

    #[test]
    fn text_names_are_caught_where_the_action_cannot_be_resolved() {
        let (_dir, data) = data_dir();
        let folder = data.to_string_lossy();
        for name in [
            "account-keys-default.store",
            "account-snapshot-default.sealed",
            "crew-signing.key",
            "service.json",
        ] {
            assert!(
                names_protected(&data, &format!("cat {folder}/{name}")),
                "{name}"
            );
        }
        assert!(names_protected(
            &data,
            &format!("{folder} holds service.json")
        ));
        assert!(names_protected(&data, "cat account-keys-default.store"));
        assert!(names_protected(&data, "rm account-snapshot-x.sealed"));
        assert!(!names_protected(
            &data,
            &format!("cat {folder}/workspace/repo/p/notes.txt")
        ));
        assert!(!names_protected(&data, "cat service.json"));
        assert!(!names_protected(
            &data,
            "cat account-keys-default.store.bak"
        ));
        assert!(!names_protected(&data, "account-keys-.store"));
    }
}
