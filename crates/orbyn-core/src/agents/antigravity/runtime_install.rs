use std::fs;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use flate2::read::GzDecoder;
use futures_util::StreamExt;
use serde_json::Value;
use sha2::{Digest, Sha512};
use tar::{Archive, EntryType};

use super::profile::{ScopedDir, is_symlink, set_dir_owner_only, set_unix_mode, unlock_tree};
use super::runtime as rt;
use super::validate_acp_executable;
use crate::error::{CoreError, Result};

fn to_json<T: serde::Serialize>(val: &T, label: &str) -> Result<String> {
    serde_json::to_string(val).map_err(|e| CoreError::Internal(format!("serialize {label}: {e}")))
}

fn err_unavailable(msg: impl Into<String>) -> CoreError {
    CoreError::EngineUnavailable(msg.into())
}

fn err_unsupported(msg: &str) -> CoreError {
    CoreError::Unsupported(msg.into())
}

fn create_new_file(path: &Path) -> std::io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

fn check_sha512_digest(hasher: Sha512, expected_hex: &str) -> Result<()> {
    if !crate::util::hex(&hasher.finalize()).eq_ignore_ascii_case(expected_hex) {
        return Err(err_unavailable(
            "The Antigravity download failed its SHA-512 checksum check.",
        ));
    }
    Ok(())
}

pub fn verify_sha512_bytes(bytes: &[u8], expected_hex: &str) -> Result<()> {
    verify_sha512_reader(bytes, expected_hex)
}

pub fn verify_sha512_file(path: &Path, expected_hex: &str) -> Result<()> {
    verify_sha512_reader(BufReader::new(fs::File::open(path)?), expected_hex)
}

fn verify_sha512_reader(mut reader: impl Read, expected_hex: &str) -> Result<()> {
    let (mut hasher, mut buf) = (Sha512::new(), [0u8; 64 * 1024]);
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            return check_sha512_digest(hasher, expected_hex);
        }
        hasher.update(&buf[..n]);
    }
}

/// Extracts a `.tar.gz` archive containing exactly one regular file named `expected_name`.
pub fn extract_single_regular_file(
    archive_path: &Path,
    expected_name: &str,
    dest_exe: &Path,
) -> Result<u64> {
    let file = fs::File::open(archive_path)?;
    let mut archive = Archive::new(GzDecoder::new(BufReader::new(file)));
    let unreadable = |_| err_unavailable("The Antigravity archive could not be read.");
    let mut entries = archive.entries().map_err(unreadable)?;
    let entry = entries
        .next()
        .ok_or_else(|| err_unsupported("The Antigravity archive was empty."))?
        .map_err(unreadable)?;
    if entry.header().entry_type() != EntryType::Regular {
        return Err(err_unsupported(
            "The Antigravity archive must contain one regular executable.",
        ));
    }
    let valid_name = {
        let path_bytes = entry.path_bytes();
        let name = std::str::from_utf8(&path_bytes)
            .map_err(|_| err_unsupported("The Antigravity archive contains an invalid path."))?;
        name == expected_name && !name.contains(['/', '\\']) && name != ".."
    };
    if !valid_name {
        return Err(err_unsupported(
            "The Antigravity archive did not contain the expected executable.",
        ));
    }
    let size_msg = "The Antigravity executable exceeded its size limit.";
    if entry.size() == 0 || entry.size() > rt::MAX_EXECUTABLE_BYTES {
        return Err(err_unsupported(size_msg));
    }
    let mut out = create_new_file(dest_exe)?;
    let copied = std::io::copy(&mut entry.take(rt::MAX_EXECUTABLE_BYTES + 1), &mut out)?;
    if copied == 0 || copied > rt::MAX_EXECUTABLE_BYTES {
        return Err(err_unsupported(size_msg));
    }
    out.sync_all()?;
    if entries.next().is_some() {
        return Err(err_unsupported(
            "The Antigravity archive must contain exactly one regular executable.",
        ));
    }
    set_unix_mode(dest_exe, 0o755)?;
    Ok(copied)
}

pub async fn fetch_latest_manifest(
    http: &reqwest::Client,
) -> Result<rt::AntigravityCliReleaseAsset> {
    let musl = cfg!(target_os = "linux")
        && (Path::new("/lib/libc.musl-aarch64.so.1").exists()
            || Path::new("/lib/libc.musl-x86_64.so.1").exists());
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let target = rt::cli_target(os, arch, musl).ok_or_else(|| {
        err_unsupported("Antigravity managed runtime is unsupported on this platform.")
    })?;
    let url = format!("{}/{target}.json", rt::ANTIGRAVITY_CLI_MANIFEST_BASE);
    let resp = tokio::time::timeout(Duration::from_secs(10), http.get(&url).send())
        .await
        .map_err(|_| err_unavailable("Antigravity manifest lookup timed out."))?
        .map_err(|err| err_unavailable(format!("Could not fetch Antigravity manifest: {err}")))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(err_unavailable(format!(
            "Antigravity manifest endpoint returned {status}."
        )));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|err| err_unavailable(format!("Invalid Antigravity manifest JSON: {err}")))?;
    rt::parse_cli_release(&body, os, arch, musl)
}

#[cfg(test)]
static LAST_BLOCKING_IO_THREADS: std::sync::Mutex<(
    Option<std::thread::ThreadId>,
    Option<std::thread::ThreadId>,
)> = std::sync::Mutex::new((None, None));

#[cfg(test)]
pub(super) fn take_blocking_io_threads()
-> (Option<std::thread::ThreadId>, Option<std::thread::ThreadId>) {
    let mut guard = LAST_BLOCKING_IO_THREADS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::mem::take(&mut *guard)
}

#[cfg(test)]
static SCOPED_DIR_DROPS: std::sync::Mutex<Vec<(std::path::PathBuf, std::thread::ThreadId)>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
pub(super) fn record_scoped_dir_drop(path: &Path) {
    SCOPED_DIR_DROPS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((path.to_path_buf(), std::thread::current().id()));
}

#[cfg(test)]
pub(super) fn take_scoped_dir_drops() -> Vec<(std::path::PathBuf, std::thread::ThreadId)> {
    std::mem::take(
        &mut *SCOPED_DIR_DROPS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
}

enum DownloadWriteMsg {
    Chunk(Vec<u8>),
    Finish,
}

pub async fn download_verified_asset(
    http: &reqwest::Client,
    asset: &rt::AntigravityCliReleaseAsset,
    dest: &Path,
) -> Result<u64> {
    download_asset(http, asset, dest, None).await
}

async fn download_asset(
    http: &reqwest::Client,
    asset: &rt::AntigravityCliReleaseAsset,
    dest: &Path,
    staging: Option<&StagingCleanup>,
) -> Result<u64> {
    let resp = http
        .get(&asset.url)
        .send()
        .await
        .map_err(|err| err_unavailable(format!("Download failed: {err}")))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(err_unavailable(format!(
            "Antigravity download returned {status}."
        )));
    }
    let limit_err = || err_unavailable("The Antigravity download exceeded its 512 MiB size limit.");
    if resp.content_length().unwrap_or(0) > rt::MAX_DOWNLOAD_BYTES {
        return Err(limit_err());
    }
    let dest_path = dest.to_path_buf();
    let expected_sha512 = asset.sha512.clone();
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let writer = spawn_staged(staging, move || -> Result<()> {
        #[cfg(test)]
        {
            LAST_BLOCKING_IO_THREADS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0 = Some(std::thread::current().id());
        }
        let mut file = create_new_file(&dest_path)?;
        let mut hasher = Sha512::new();
        while let Some(msg) = rx.blocking_recv() {
            match msg {
                DownloadWriteMsg::Chunk(chunk) => {
                    hasher.update(&chunk);
                    file.write_all(&chunk)?;
                }
                DownloadWriteMsg::Finish => {
                    file.sync_all()?;
                    return check_sha512_digest(hasher, &expected_sha512);
                }
            }
        }
        Ok(())
    });
    let (mut total, mut stream) = (0u64, resp.bytes_stream());
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(chunk) => chunk,
            Err(err) => {
                drop(tx);
                let _ = writer.await;
                return Err(err_unavailable(format!("Download stream error: {err}")));
            }
        };
        total = total.saturating_add(chunk.len() as u64);
        if total > rt::MAX_DOWNLOAD_BYTES {
            drop(tx);
            let _ = writer.await;
            return Err(limit_err());
        }
        if tx
            .send(DownloadWriteMsg::Chunk(chunk.to_vec()))
            .await
            .is_err()
        {
            break;
        }
    }
    let _ = tx.send(DownloadWriteMsg::Finish).await;
    drop(tx);
    writer.await.map_err(|err| {
        CoreError::Internal(format!("Antigravity download writer failed: {err}"))
    })??;
    Ok(total)
}

fn unpack_staged_asset(
    format: rt::AssetFormat,
    archive_path: &Path,
    runtime_dir: &Path,
    exe_name: &str,
) -> Result<u64> {
    #[cfg(test)]
    {
        LAST_BLOCKING_IO_THREADS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .1 = Some(std::thread::current().id());
    }
    fs::create_dir_all(runtime_dir)?;
    let exe_path = runtime_dir.join(exe_name);
    let bytes = match format {
        rt::AssetFormat::Executable => {
            let copied = fs::copy(archive_path, &exe_path)?;
            set_unix_mode(&exe_path, 0o755)?;
            copied
        }
        rt::AssetFormat::TarGz => extract_single_regular_file(archive_path, exe_name, &exe_path)?,
    };
    let _ = fs::remove_file(archive_path);
    Ok(bytes)
}

/// Removes a staging folder off the Tokio worker, on success, failure and cancellation.
pub(super) struct StagingCleanup(Option<Arc<ScopedDir>>);

/// Aborting the installer detaches a running blocking task. Keep its files alive
/// until that task has closed its handles, even if it hasn't started work yet.
pub(super) fn spawn_staged<T: Send + 'static>(
    staging: Option<&StagingCleanup>,
    work: impl FnOnce() -> T + Send + 'static,
) -> tokio::task::JoinHandle<T> {
    let guard = staging.map(|s| Arc::clone(s.dir()));
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        work()
    })
}

impl StagingCleanup {
    pub(super) fn new(dir: ScopedDir) -> Self {
        Self(Some(Arc::new(dir)))
    }

    fn dir(&self) -> &Arc<ScopedDir> {
        self.0.as_ref().expect("staging is held until finish")
    }

    async fn finish(mut self) {
        if let Some(staging) = self.0.take() {
            let _ = tokio::task::spawn_blocking(move || drop(staging)).await;
        }
    }
}

impl Drop for StagingCleanup {
    fn drop(&mut self) {
        let Some(staging) = self.0.take().and_then(Arc::into_inner) else {
            return;
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || drop(staging));
        } else {
            drop(staging);
        }
    }
}

pub async fn install_asset(
    data_dir: &Path,
    http: &reqwest::Client,
    asset: &rt::AntigravityCliReleaseAsset,
) -> Result<rt::AntigravityExecutable> {
    let managed_dir = rt::managed_root_dir(data_dir);
    let versions_dir = managed_dir.join("versions");
    let data_dir_owned = data_dir.to_path_buf();
    let managed_prep = managed_dir.clone();
    let versions_prep = versions_dir.clone();
    let release_id = asset.sha512[..64].to_owned();
    let version = asset.version.clone();
    let release_prep = release_id.clone();
    let staging = tokio::task::spawn_blocking(
        move || -> Result<std::result::Result<StagingCleanup, rt::AntigravityExecutable>> {
            if is_symlink(&managed_prep) || is_symlink(&versions_prep) {
                return Err(err_unavailable(
                    "The managed Antigravity directory is a symbolic link.",
                ));
            }
            fs::create_dir_all(&versions_prep)?;
            set_dir_owner_only(&managed_prep)?;
            if versions_prep.join(&release_prep).exists()
                && let Some(existing) = rt::resolve_managed(&data_dir_owned).ok().flatten()
                && existing.version.as_deref() == Some(version.as_str())
            {
                return Ok(Err(existing));
            }
            Ok(Ok(StagingCleanup::new(ScopedDir::create_in(
                &versions_prep,
                ".install-",
            )?)))
        },
    )
    .await
    .map_err(|err| CoreError::Internal(format!("Antigravity staging task failed: {err}")))??;
    let staging = match staging {
        Ok(dir) => dir,
        Err(existing) => return Ok(existing),
    };
    let held = Some(&staging);
    let staging_root = &staging.dir().0;
    let installed = async move {
        let archive_path = staging_root.join("download");
        download_asset(http, asset, &archive_path, held).await?;
        let runtime_dir = staging_root.join("runtime");
        let exe_path = runtime_dir.join(&asset.executable_name);
        let format = asset.format;
        let archive_unpack = archive_path.clone();
        let runtime_unpack = runtime_dir.clone();
        let exe_name_unpack = asset.executable_name.clone();
        let bytes = spawn_staged(held, move || {
            unpack_staged_asset(format, &archive_unpack, &runtime_unpack, &exe_name_unpack)
        })
        .await
        .map_err(|err| CoreError::Internal(format!("Antigravity unpack task failed: {err}")))??;
        validate_acp_executable(&exe_path, &asset.version).await?;
        let version_activate = asset.version.clone();
        let exe_name_activate = asset.executable_name.clone();
        spawn_staged(held, move || {
            activate_staged_release(
                &managed_dir,
                &versions_dir,
                &runtime_dir,
                &release_id,
                &version_activate,
                &exe_name_activate,
                bytes,
            )
        })
        .await
        .map_err(|err| CoreError::Internal(format!("Antigravity activation task failed: {err}")))?
    }
    .await;
    staging.finish().await;
    installed
}

pub(crate) fn activate_staged_release(
    managed_dir: &Path,
    versions_dir: &Path,
    staged_runtime_dir: &Path,
    release_id: &str,
    version: &str,
    exe_name: &str,
    bytes: u64,
) -> Result<rt::AntigravityExecutable> {
    if !rt::is_release_id(release_id) {
        return Err(CoreError::Invalid("Invalid Antigravity release id.".into()));
    }
    let destination = versions_dir.join(release_id);
    if destination.exists() {
        unlock_tree(&destination);
        let _ = fs::remove_dir_all(&destination);
    }
    let record = rt::InstalledRelease {
        release_id: release_id.to_owned(),
        version: version.to_owned(),
        executable: rt::InstalledExecutable {
            name: exe_name.to_owned(),
            bytes,
        },
    };
    let record_json = to_json(&record, "record")?;
    let staged_record = staged_runtime_dir.join(rt::RELEASE_RECORD);
    crate::util::write_private(&staged_record, record_json.as_bytes())?;
    set_unix_mode(&staged_runtime_dir.join(exe_name), 0o555)?;
    set_unix_mode(&staged_record, 0o400)?;
    fs::rename(staged_runtime_dir, &destination)?;
    set_unix_mode(&destination, 0o500)?;
    let active = rt::ActiveRelease {
        release_id: release_id.to_owned(),
    };
    let active_json = to_json(&active, "active")?;
    crate::util::write_private_atomic(&managed_dir.join(rt::ACTIVE_FILE), active_json.as_bytes())?;
    prune_inactive_releases(versions_dir, release_id);
    Ok(rt::AntigravityExecutable {
        executable_path: destination.join(exe_name),
        source: rt::ExecutableSource::Managed,
        version: Some(version.to_owned()),
        managed_version_dir: Some(destination),
    })
}

fn prune_inactive_releases(versions_dir: &Path, active_id: &str) {
    let Ok(entries) = fs::read_dir(versions_dir) else {
        return;
    };
    for entry in entries.flatten() {
        if let Some(name) = entry.file_name().to_str()
            && name != active_id
            && rt::is_release_id(name)
        {
            unlock_tree(&entry.path());
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

pub fn remove_managed(data_dir: &Path) -> Result<()> {
    let managed_dir = rt::managed_root_dir(data_dir);
    if is_symlink(&managed_dir) {
        fs::remove_file(&managed_dir)?;
    } else if managed_dir.exists() {
        unlock_tree(&managed_dir);
        fs::remove_dir_all(&managed_dir)?;
    }
    Ok(())
}
