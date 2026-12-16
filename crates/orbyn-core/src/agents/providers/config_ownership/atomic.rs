//! Content generations and atomic writes for a provider's profile file. A write creates a
//! unique sibling temp file, syncs it, renames it over the target, verifies the written bytes,
//! and restores the prior bytes if verification fails. A symbolic-link target is refused
//! rather than replaced.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Largest profile Orbyn reads or edits. A larger file is reported, never truncated.
pub(crate) const MAX_PROFILE_BYTES: u64 = 1024 * 1024;

static WRITE_LOCK: Mutex<()> = Mutex::new(());
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Serializes Orbyn's own profile writes inside this service. A provider editing the file
/// at the same time is caught by the content generation compared before a write.
pub(crate) fn lock_writes() -> std::sync::MutexGuard<'static, ()> {
    WRITE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Raw bytes read from one profile file, with the generation a write must present.
#[derive(Clone, Debug)]
pub(crate) struct RawProfile {
    pub bytes: Vec<u8>,
    pub exists: bool,
    pub generation: String,
}

/// The generation token for file bytes. `absent` means the file does not exist.
pub(crate) fn generation_of(bytes: Option<&[u8]>) -> String {
    match bytes {
        Some(bytes) => format!("sha256:{}", crate::util::sha256_hex(bytes)),
        None => "absent".to_owned(),
    }
}

/// Reads a profile file, refusing a symbolic link or an over-large file.
pub(crate) fn read_profile(path: &Path) -> Result<RawProfile, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RawProfile {
                bytes: Vec::new(),
                exists: false,
                generation: generation_of(None),
            });
        }
        Err(error) => return Err(format!("The profile could not be read: {error}.")),
    };
    if metadata.file_type().is_symlink() {
        return Err(
            "The profile file is a symbolic link. Orbyn will not replace it; edit the file it points at."
                .to_owned(),
        );
    }
    if !metadata.is_file() {
        return Err("The profile path is not a file.".to_owned());
    }
    if metadata.len() > MAX_PROFILE_BYTES {
        return Err("The profile file is too large for Orbyn to edit safely.".to_owned());
    }
    let bytes =
        fs::read(path).map_err(|error| format!("The profile could not be read: {error}."))?;
    Ok(RawProfile {
        exists: true,
        generation: generation_of(Some(&bytes)),
        bytes,
    })
}

/// Writes `new_bytes` atomically over `path` and verifies the result. When `verify` fails,
/// the prior bytes are restored (or a newly created file is removed) and the error says so.
/// The caller must hold [`lock_writes`].
pub(crate) fn write_atomic(
    path: &Path,
    new_bytes: &[u8],
    prior: Option<&[u8]>,
    verify: impl FnOnce(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    write_bytes_atomic(path, new_bytes)?;
    let written =
        fs::read(path).map_err(|error| format!("The profile could not be read back: {error}."))?;
    if let Err(reason) = verify(&written) {
        let restore = match prior {
            Some(bytes) => write_bytes_atomic(path, bytes),
            None => match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(format!("the new file could not be removed: {error}")),
            },
        };
        return Err(match restore {
            Ok(()) => format!("{reason} The previous version was restored."),
            Err(error) => format!("{reason} The previous version could not be restored: {error}."),
        });
    }
    Ok(())
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    fs::create_dir_all(&parent)
        .map_err(|error| format!("The profile folder could not be created: {error}."))?;
    let existing_mode = fs::metadata(path)
        .ok()
        .map(|metadata| metadata.permissions());
    let temp = temp_path(path)?;
    let result = (|| -> Result<(), String> {
        let mut file = open_private_temp(&temp)?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|error| format!("The profile could not be written: {error}."))?;
        drop(file);
        if let Some(permissions) = &existing_mode {
            fs::set_permissions(&temp, permissions.clone())
                .map_err(|error| format!("The profile permissions could not be kept: {error}."))?;
        }
        fs::rename(&temp, path)
            .map_err(|error| format!("The profile could not be replaced: {error}."))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    } else {
        sync_folder(&parent);
    }
    result
}

fn temp_path(path: &Path) -> Result<PathBuf, String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "The profile path has no usable file name.".to_owned())?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let nonce = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    Ok(parent.join(format!(".{name}.orbyn-{}-{nonce}.tmp", std::process::id())))
}

/// A new sibling temp file is created exclusively, never following an existing path.
fn open_private_temp(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .map_err(|error| format!("A temporary profile file could not be created: {error}."))
}

fn sync_folder(folder: &Path) {
    #[cfg(unix)]
    if let Ok(handle) = File::open(folder) {
        let _ = handle.sync_all();
    }
    #[cfg(not(unix))]
    let _ = folder;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> crate::testing::TempDir {
        let dir = crate::testing::TempDir::new();
        let _ = name;
        dir
    }

    fn siblings(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn generation_follows_content_and_absent_is_its_own_token() {
        let dir = temp_dir("gen");
        let path = dir.path().join("config.toml");
        let absent = read_profile(&path).unwrap();
        assert!(!absent.exists);
        assert_eq!(absent.generation, "absent");
        fs::write(&path, "a = 1\n").unwrap();
        let first = read_profile(&path).unwrap();
        assert!(first.generation.starts_with("sha256:"));
        fs::write(&path, "a = 2\n").unwrap();
        let second = read_profile(&path).unwrap();
        assert_ne!(first.generation, second.generation);
    }

    #[test]
    fn a_successful_write_replaces_atomically_and_leaves_no_temp_file() {
        let dir = temp_dir("atomic");
        let path = dir.path().join("settings.json");
        fs::write(&path, "old").unwrap();
        write_atomic(&path, b"new", Some(b"old"), |bytes| {
            (bytes == b"new").then_some(()).ok_or("bad".into())
        })
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(siblings(dir.path()), vec!["settings.json"]);
    }

    #[test]
    fn a_failed_verification_restores_the_prior_version_and_says_so() {
        let dir = temp_dir("rollback");
        let path = dir.path().join("config.toml");
        fs::write(&path, "# keep me\nmodel = \"old\"\n").unwrap();
        let prior = fs::read(&path).unwrap();
        let error = write_atomic(&path, b"model = \"new\"\n", Some(&prior), |_| {
            Err("The written profile did not parse.".into())
        })
        .unwrap_err();
        assert!(error.contains("previous version was restored"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), prior);
        assert_eq!(siblings(dir.path()), vec!["config.toml"]);
    }

    #[test]
    fn a_failed_verification_of_a_new_file_removes_it() {
        let dir = temp_dir("rollback-new");
        let path = dir.path().join("config.toml");
        let error = write_atomic(&path, b"model = 1\n", None, |_| {
            Err("The written profile did not parse.".into())
        })
        .unwrap_err();
        assert!(error.contains("previous version was restored"), "{error}");
        assert!(!path.exists());
        assert!(siblings(dir.path()).is_empty());
    }

    #[test]
    fn a_new_file_is_private_on_unix() {
        let dir = temp_dir("mode");
        let path = dir.path().join("settings.json");
        write_atomic(&path, b"{}", None, |_| Ok(())).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_profile_is_refused_rather_than_replaced() {
        let dir = temp_dir("symlink");
        let target = dir.path().join("real.toml");
        fs::write(&target, "model = \"a\"\n").unwrap();
        let link = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let error = read_profile(&link).unwrap_err();
        assert!(error.contains("symbolic link"), "{error}");
    }
}
