//! Local managed credentials. The service profile owns the parent of the
//! dedicated private directory. Never repair or truncate an untrusted store.
use super::CredentialError;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::path::Path;
use zeroize::Zeroizing;

#[cfg_attr(unix, path = "file/unix.rs")]
#[cfg_attr(windows, path = "file/windows.rs")]
mod platform;
#[cfg(test)]
mod tests;

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const LOCK: &str = "auth.lock";

enum Open {
    Read,
    Lock,
    Stage,
}

fn failure(err: io::Error) -> CredentialError {
    if err.kind() == ErrorKind::InvalidData {
        CredentialError::Damaged
    } else if err.kind() == ErrorKind::PermissionDenied {
        CredentialError::AccessDenied("Check local provider file ownership and permissions".into())
    } else {
        CredentialError::StoreUnavailable("Could not access the local provider file".into())
    }
}

fn parent(path: &Path) -> io::Result<&Path> {
    path.parent().ok_or_else(|| ErrorKind::InvalidInput.into())
}

/// The caller owns zeroizing the returned bytes.
pub(super) fn read(path: &Path) -> Result<Option<Vec<u8>>, CredentialError> {
    let result = parent(path)
        .and_then(|dir| platform::directory(dir, false))
        .and_then(|dir| load(&dir, path));
    match result {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        result => result.map(Some).map_err(failure),
    }
}

fn load(dir: &File, path: &Path) -> io::Result<Vec<u8>> {
    let mut source = platform::open(dir, path, Open::Read)?;
    let len = source.metadata()?.len();
    if len == 0 || len > MAX_BYTES {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut bytes = Zeroizing::new(vec![0; len as usize]);
    source.read_exact(&mut bytes)?;
    Ok(std::mem::take(&mut *bytes))
}

pub(super) fn update<T>(
    path: &Path,
    f: impl FnOnce(Option<&[u8]>) -> Result<(Vec<u8>, T), CredentialError>,
) -> Result<T, CredentialError> {
    update_with_sync(path, f, platform::sync)
}

fn update_with_sync<T>(
    path: &Path,
    f: impl FnOnce(Option<&[u8]>) -> Result<(Vec<u8>, T), CredentialError>,
    sync: impl FnOnce(&File) -> io::Result<()>,
) -> Result<T, CredentialError> {
    let base = parent(path).map_err(failure)?;
    let dir = platform::directory(base, true).map_err(failure)?;
    // The lock inode survives replacement of the credential file.
    let lock = platform::open(&dir, &base.join(LOCK), Open::Lock).map_err(failure)?;
    lock.lock().map_err(failure)?;
    let current = match load(&dir, path) {
        Ok(bytes) => Some(Zeroizing::new(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(failure(e)),
    };
    let (bytes, value) = f(current.as_ref().map(|b| b.as_slice()))?;
    let bytes = Zeroizing::new(bytes);
    if bytes.is_empty() || bytes.len() as u64 > MAX_BYTES {
        return Err(failure(ErrorKind::InvalidData.into()));
    }
    let stage = base.join(format!(".auth-{}.tmp", crate::util::new_id()));
    let mut out = platform::open(&dir, &stage, Open::Stage).map_err(failure)?;
    let written = out.write_all(&bytes).and_then(|()| out.sync_all());
    drop(out);
    if let Err(e) = written.and_then(|()| platform::publish(&dir, &stage, path)) {
        platform::discard(&dir, &stage);
        return Err(failure(e));
    }
    // Rename has committed. Never report a pre-publication error or attempt
    // rollback here. The manager knows whether SQLite has also committed.
    sync(&dir).map_err(|_| CredentialError::PublicationUncertain)?;
    Ok(value)
}
