#[cfg(unix)]
use super::StageLockGuard;
use super::{
    HELPER_APP_NAME, HELPER_SHA256_STAMP, StageResult, compute_helper_bundle_sha256,
    copy_dir_recursive, create_dir_rwx, random_hex, write_stamp,
};
use std::{fs, io, path::Path};

fn check_tree(path: &Path) -> io::Result<()> {
    let kind = fs::symlink_metadata(path)?.file_type();
    if kind.is_dir() {
        for entry in fs::read_dir(path)? {
            check_tree(&entry?.path())?;
        }
    } else if !kind.is_file() {
        return Err(io::Error::other(
            "Unexpected link or device in helper bundle",
        ));
    }
    Ok(())
}

pub(in super::super) fn stage_into(
    source_app: &Path,
    stage_dir: &Path,
    state: &Path,
    verify: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<StageResult> {
    create_dir_rwx(state)?;
    for root in [stage_dir, state] {
        if !fs::symlink_metadata(root)?.is_dir() {
            return Err(io::Error::other("Expected a real helper directory"));
        }
    }
    #[cfg(unix)]
    let _lock = StageLockGuard::acquire(state)?;
    check_tree(source_app)?;
    verify(source_app)?;
    let sha256 = compute_helper_bundle_sha256(source_app)?;
    let staged_app = stage_dir.join(HELPER_APP_NAME);
    let stamp = state.join(HELPER_SHA256_STAMP);
    match fs::symlink_metadata(&stamp) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(io::Error::other("Invalid helper receipt")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let exists = match fs::symlink_metadata(&staged_app) {
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    if exists {
        check_tree(&staged_app)?;
        verify(&staged_app)?;
        let actual = compute_helper_bundle_sha256(&staged_app)?;
        if actual == sha256 {
            if !fs::read_to_string(&stamp).is_ok_and(|s| s.trim() == sha256) {
                write_stamp(&stamp, &sha256)?;
            }
            return Ok(StageResult {
                staged_app,
                sha256,
                copied: false,
            });
        }
        if !fs::read_to_string(&stamp).is_ok_and(|s| s.trim() == actual) {
            return Err(io::Error::other(
                "Refusing to overwrite an unmanaged helper",
            ));
        }
    }
    let nonce = random_hex(8)?;
    let temp = stage_dir.join(format!(".{HELPER_APP_NAME}.staging.{nonce}.app"));
    fs::create_dir(&temp)?;
    let install = || {
        copy_dir_recursive(source_app, &temp)?;
        check_tree(&temp)?;
        verify(&temp)?;
        if compute_helper_bundle_sha256(&temp)? != sha256 {
            return Err(io::Error::other("Helper changed during installation"));
        }
        #[cfg(target_os = "macos")]
        super::super::installation::publish(&temp, &staged_app, exists)?;
        #[cfg(not(target_os = "macos"))]
        if exists {
            let old = stage_dir.join(format!(".{HELPER_APP_NAME}.old.{nonce}"));
            fs::rename(&staged_app, &old)?;
            if let Err(err) = fs::rename(&temp, &staged_app) {
                fs::rename(&old, &staged_app)?;
                return Err(err);
            }
            let _ = fs::remove_dir_all(old);
        } else {
            fs::rename(&temp, &staged_app)?;
        }
        write_stamp(&stamp, &sha256)
    };
    let result = install();
    // A successful macOS swap leaves the replaced bundle at the temporary path.
    let _ = fs::remove_dir_all(&temp);
    result?;
    Ok(StageResult {
        staged_app,
        sha256,
        copied: true,
    })
}
