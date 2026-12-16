//! Small shared primitives: ids, timestamps, random tokens, hex and owner-only files.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::error::{CoreError, Result};
use sha2::{Digest, Sha256};

pub use crate::device_name::{local_device_name, sanitize_text};
pub mod json;
pub use crate::link_scan;
pub use crate::path_patterns;
pub mod primitives;
pub mod swr;
pub use crate::text_models;

/// The current user's home folder: `HOME`, else `USERPROFILE` (checked on every OS).
/// An empty `HOME` is still returned.
pub fn home_dir() -> Option<PathBuf> {
    home_from(std::env::var_os("HOME"), std::env::var_os("USERPROFILE"))
}

fn home_from(home: Option<OsString>, profile: Option<OsString>) -> Option<PathBuf> {
    home.or(profile).map(PathBuf::from)
}

/// The account's own home folder from the operating system, never from `HOME` or
/// `USERPROFILE`: a launcher can relocate those, so a path that decides which profile the
/// app reads is not taken from an environment it may have inherited (#1105).
#[cfg(unix)]
pub fn account_home() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut buffer = vec![0u8; 16 * 1024];
    // SAFETY: `passwd` is plain data; the buffer outlives the call and its size is passed; `pw_dir` is read only on success, while
    // the buffer is alive, and copied out.
    unsafe {
        let mut entry: libc::passwd = std::mem::zeroed();
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        let status = libc::getpwuid_r(
            libc::getuid(),
            &mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        );
        if status != 0 || found.is_null() || entry.pw_dir.is_null() {
            return None;
        }
        let dir = std::ffi::CStr::from_ptr(entry.pw_dir).to_bytes().to_vec();
        (!dir.is_empty()).then(|| PathBuf::from(OsString::from_vec(dir)))
    }
}

/// The account's profile folder from the shell's known-folder database, for the same
/// reason as the Unix branch.
#[cfg(windows)]
pub fn account_home() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Profile, SHGetKnownFolderPath};
    let mut raw: *mut u16 = std::ptr::null_mut();
    // SAFETY: the known-folder id is a valid constant; the call either fails or writes one null-terminated string allocated with
    // `CoTaskMemAlloc`, which is copied out before it is freed.
    unsafe {
        if SHGetKnownFolderPath(&FOLDERID_Profile, 0, std::ptr::null_mut(), &mut raw) < 0
            || raw.is_null()
        {
            return None;
        }
        let mut len = 0usize;
        while *raw.add(len) != 0 {
            len += 1;
        }
        let text = std::slice::from_raw_parts(raw, len).to_vec();
        CoTaskMemFree(raw.cast());
        let home = PathBuf::from(OsString::from_wide(&text));
        (!home.as_os_str().is_empty()).then_some(home)
    }
}

/// A platform without a user database the app can ask reports no account home, and the
/// caller then keeps the home its environment names.
#[cfg(not(any(unix, windows)))]
pub fn account_home() -> Option<PathBuf> {
    None
}

/// Every mounted drive root, such as `C:\`, in the order Windows reports them.
/// Empty elsewhere: one Unix tree already reaches every folder.
#[cfg(windows)]
pub fn drive_roots() -> Vec<PathBuf> {
    use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
    // SAFETY: GetLogicalDrives takes no arguments and writes no memory this
    // process owns; a zero answer means the call failed and names no drive.
    let mask = unsafe { GetLogicalDrives() };
    drive_roots_from_mask(mask)
}

#[cfg(not(windows))]
pub fn drive_roots() -> Vec<PathBuf> {
    Vec::new()
}

/// The drive roots a `GetLogicalDrives` bitmap names, bit 0 being `A:`. Windows
/// has 26 letters, so higher bits name nothing.
pub fn drive_roots_from_mask(mask: u32) -> Vec<PathBuf> {
    (0..26u8)
        .filter(|letter| mask & (1 << letter) != 0)
        .map(|letter| PathBuf::from(format!("{}:\\", char::from(b'A' + letter))))
        .collect()
}

pub fn new_id() -> String {
    ulid::Ulid::generate().to_string().to_lowercase()
}

pub fn now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

/// An RFC 3339 time for unix seconds.
pub fn format_unix(seconds: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(seconds)
        .ok()
        .and_then(|t| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_owned())
}

/// Unix seconds for an RFC 3339 time.
pub fn parse_time(text: &str) -> Option<i64> {
    time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
        .ok()
        .map(time::OffsetDateTime::unix_timestamp)
}

pub fn unix_now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

/// Unix milliseconds, for times two quick writes must not share.
pub fn unix_now_ms() -> i64 {
    i64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000)
        .unwrap_or(i64::MAX)
}

pub fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|error| CoreError::Internal(format!("system randomness failed: {error}")))?;
    Ok(bytes)
}

/// A 256-bit random value as lowercase hex.
pub fn random_token() -> Result<String> {
    Ok(hex(&random_bytes::<32>()?))
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(text.get(index..index + 2)?, 16).ok())
        .collect()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// A key for the approval ledger's binding hash, drawn once per process. It lives in memory only: the holds and grants it binds
/// live there too, so there is nothing to verify after a restart, and nothing on disk carries it.
static BINDING_KEY: LazyLock<Option<[u8; 32]>> = LazyLock::new(|| random_bytes::<32>().ok());

/// An HMAC-SHA256 of `message` with this process's binding key, as lowercase hex. `None` when the OS random source failed at
/// start, and the caller then holds nothing: a binding that cannot be keyed is never computed from a guessable digest.
pub fn binding_hmac(message: &str) -> Option<String> {
    let key = (*BINDING_KEY).as_ref()?;
    Some(hex(&hmac_sha256(key, message.as_bytes())))
}

/// HMAC-SHA256 (RFC 2104) over the workspace's own SHA-256, so the one keyed hash this app needs adds no dependency.
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|byte| byte ^ 0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.map(|byte| byte ^ 0x5c));
    outer.update(inner);
    outer.finalize().into()
}

/// Compares through digests so the comparison leaks nothing about the secret.
pub fn secrets_match(presented: &str, expected_sha256_hex: &str) -> bool {
    let presented = Sha256::digest(presented.as_bytes());
    let Some(expected) = from_hex(expected_sha256_hex) else {
        return false;
    };
    if expected.len() != presented.len() {
        return false;
    }
    presented
        .iter()
        .zip(expected.iter())
        .fold(0u8, |diff, (left, right)| diff | (left ^ right))
        == 0
}

/// Compares two secrets of the same text form without stopping at the first difference.
pub fn same_secret(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

/// Writes a file readable only by the current user.
///
/// On Unix the mode is set at creation. Windows has no mode bits: the file
/// inherits the ACL of the per-user app-data directory, which already excludes
/// other non-administrator users (see docs/architecture.md, Persistence).
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        file.write_all(bytes)?;
    }
    #[cfg(not(unix))]
    std::fs::write(path, bytes)?;
    Ok(())
}

/// Publishes a complete owner-only file by same-directory rename. Readers see
/// the previous contents or the new contents, never a truncated intermediate.
pub fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let temporary = parent.join(format!(".orbyn-private-{}.tmp", new_id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    // This guard exists only after create_new proves the file is ours.
    let mut staging = PrivateStaging(Some(temporary));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)?;
    drop(file);
    std::fs::rename(staging.0.as_ref().expect("owned staging file"), path)?;
    staging.0 = None;
    Ok(())
}

struct PrivateStaging(Option<std::path::PathBuf>);
impl Drop for PrivateStaging {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            // Best-effort cleanup of our own incomplete publication only.
            if let Err(error) = std::fs::remove_file(path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(%error, "could not remove private staging file");
            }
        }
    }
}

/// Resolves a path for use with other programs. Windows canonical paths carry a
/// `\\?\` prefix that many tools, Git and Node among them, cannot read.
pub fn canonicalize(path: &Path) -> std::io::Result<std::path::PathBuf> {
    let resolved = std::fs::canonicalize(path)?;
    Ok(strip_verbatim(&resolved.to_string_lossy()).into())
}

/// Drops the verbatim prefix unless that would change what the path names: without
/// it Windows reads `CON` as a device, trims trailing dots and limits the length.
pub fn strip_verbatim(path: &str) -> String {
    let (plain, tail) = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        (format!(r"\\{rest}"), rest)
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        (rest.to_owned(), rest)
    } else {
        return path.to_owned();
    };
    let kept = tail.split('\\').all(|part| !needs_verbatim(part));
    if kept && plain.len() < MAX_PLAIN_PATH {
        plain
    } else {
        path.to_owned()
    }
}

/// `MAX_PATH`, leaving room for the terminator.
const MAX_PLAIN_PATH: usize = 260;

fn needs_verbatim(part: &str) -> bool {
    if part.ends_with(['.', ' ']) && part != "." && part != ".." {
        return true;
    }
    let stem = part.split('.').next().unwrap_or(part).to_ascii_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|rest| {
            matches!(
                rest,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    };
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
}

/// Keeps the tail of diagnostic output that is safe to bound.
pub fn tail(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.trim().to_owned();
    }
    let mut start = text.len() - max_bytes;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_comes_from_home_then_userprofile() {
        let os = |text: &str| Some(OsString::from(text));
        assert_eq!(home_from(os("/h"), os("/p")), Some(PathBuf::from("/h")));
        assert_eq!(home_from(None, os("/p")), Some(PathBuf::from("/p")));
        assert_eq!(home_from(None, None), None);
        // An empty HOME is returned as it is, not skipped.
        assert_eq!(home_from(os(""), os("/p")), Some(PathBuf::new()));
    }

    #[cfg(unix)]
    #[test]
    fn private_files_are_written_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testing::TempDir::new();
        let path = dir.path().join("account-keys-default.store");
        write_private_atomic(&path, b"owner only").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn published_private_files_are_never_partial() {
        use std::sync::{
            Arc, Barrier,
            atomic::{AtomicBool, Ordering},
        };
        let dir = crate::testing::TempDir::new();
        let path = dir.path().join("service.json");
        let one = Arc::new(vec![b'a'; 512 * 1024]);
        let two = Arc::new(vec![b'b'; 512 * 1024]);
        write_private_atomic(&path, &one).unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let barrier = Arc::new(Barrier::new(2));
        let writing = {
            let (path, one, two, done, barrier) = (
                path.clone(),
                one.clone(),
                two.clone(),
                done.clone(),
                barrier.clone(),
            );
            std::thread::spawn(move || {
                barrier.wait();
                let result: Result<()> = (|| {
                    for index in 0..32 {
                        write_private_atomic(&path, if index % 2 == 0 { &two } else { &one })?;
                    }
                    Ok(())
                })();
                done.store(true, Ordering::Release);
                result
            })
        };
        barrier.wait();
        let mut partial = None;
        while !done.load(Ordering::Acquire) {
            match std::fs::read(&path) {
                Ok(bytes) if bytes == *one || bytes == *two => {}
                Ok(bytes) => {
                    partial = Some(format!("Observed {} of {} bytes", bytes.len(), one.len()));
                    break;
                }
                Err(error) => {
                    partial = Some(error.to_string());
                    break;
                }
            }
        }
        writing.join().unwrap().unwrap();
        assert!(partial.is_none(), "{}", partial.unwrap_or_default());
    }

    #[test]
    fn failed_private_publication_keeps_the_destination_and_cleans_its_staging_file() {
        let dir = crate::testing::TempDir::new();
        let destination = dir.path().join("directory");
        std::fs::create_dir(&destination).unwrap();
        assert!(write_private_atomic(&destination, b"not a directory").is_err());
        assert!(destination.is_dir());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn the_verbatim_prefix_goes_only_when_the_path_means_the_same_without_it() {
        assert_eq!(strip_verbatim(r"\\?\C:\work\app"), r"C:\work\app");
        assert_eq!(strip_verbatim(r"\\?\UNC\host\share\a"), r"\\host\share\a");
        assert_eq!(strip_verbatim(r"/already/plain"), r"/already/plain");
        for kept in [
            r"\\?\C:\work\CON",
            r"\\?\C:\work\nul.txt",
            r"\\?\C:\work\COM1\x",
            r"\\?\C:\work\LPT²",
            r"\\?\C:\work\name.",
            r"\\?\C:\work\name ",
        ] {
            assert_eq!(strip_verbatim(kept), kept);
        }
        let long = format!(r"\\?\C:\{}", "a".repeat(300));
        assert_eq!(strip_verbatim(&long), long);
        assert_eq!(
            strip_verbatim(r"\\?\C:\console\company"),
            r"C:\console\company"
        );
    }

    #[test]
    fn hex_round_trips_and_rejects_odd_input() {
        assert_eq!(from_hex(&hex(&[0, 171, 255])).unwrap(), vec![0, 171, 255]);
        assert!(from_hex("abc").is_none());
        assert!(from_hex("zz").is_none());
    }

    #[test]
    fn sha256_hex_keeps_standard_digest_encoding() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// The RFC 4231 vectors for HMAC-SHA256, run at Test case 1, 2 and 6.
    #[test]
    fn hmac_sha256_matches_the_rfc_4231_vectors() {
        assert_eq!(
            hex(&hmac_sha256(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn the_process_binding_is_keyed_stable_and_hex() {
        let first = binding_hmac("the same fields").unwrap();
        assert_eq!(first, binding_hmac("the same fields").unwrap());
        assert_ne!(first, binding_hmac("other fields").unwrap());
        assert_ne!(
            first,
            sha256_hex(b"the same fields"),
            "a keyed binding is not a plain digest of the message"
        );
        assert_eq!(first.chars().count(), 64);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn secret_comparison_needs_the_exact_value() {
        let expected = sha256_hex(b"secret");
        assert!(secrets_match("secret", &expected));
        assert!(!secrets_match("secreT", &expected));
        assert!(!secrets_match("secret", "not hex"));
    }

    #[test]
    fn verbatim_prefixes_are_removed() {
        assert_eq!(strip_verbatim(r"\\?\C:\repo"), r"C:\repo");
        assert_eq!(strip_verbatim(r"\\?\UNC\host\share"), r"\\host\share");
        assert_eq!(strip_verbatim("/usr/bin"), "/usr/bin");
    }

    #[test]
    fn drive_roots_follow_the_bitmap() {
        assert!(drive_roots_from_mask(0).is_empty());
        assert_eq!(
            drive_roots_from_mask(0b111),
            [
                PathBuf::from(r"A:\"),
                PathBuf::from(r"B:\"),
                PathBuf::from(r"C:\"),
            ]
        );
        assert_eq!(
            drive_roots_from_mask((1 << 2) | (1 << 7) | (1 << 25)),
            [
                PathBuf::from(r"C:\"),
                PathBuf::from(r"H:\"),
                PathBuf::from(r"Z:\"),
            ]
        );
        assert!(drive_roots_from_mask(1 << 26).is_empty());
        assert_eq!(drive_roots_from_mask(u32::MAX).len(), 26);
    }

    #[cfg(not(windows))]
    #[test]
    fn one_unix_tree_has_no_drive_roots() {
        assert!(drive_roots().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn every_mounted_drive_root_is_the_root_of_its_drive() {
        let roots = drive_roots();
        let cwd = canonicalize(&std::env::current_dir().expect("current directory"))
            .expect("canonical current directory");
        let current = cwd.ancestors().last().expect("drive root").to_path_buf();
        assert!(
            roots.contains(&current),
            "{roots:?} misses the current drive root {}",
            current.display()
        );
        let mut named: Vec<String> = Vec::new();
        for root in &roots {
            assert!(root.is_absolute(), "{root:?} is not absolute");
            assert_eq!(root.parent(), None, "{root:?} is not a root");
            let text = root.to_string_lossy().into_owned();
            assert!(!named.contains(&text), "{text} is listed twice");
            named.push(text);
        }
    }

    #[test]
    fn tail_keeps_character_boundaries() {
        assert_eq!(tail("ééé", 3), "é");
    }
}
