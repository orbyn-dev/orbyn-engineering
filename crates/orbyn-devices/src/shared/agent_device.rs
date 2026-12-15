//! The optional `agent-device` install (docs/devices.md, H21).
//!
//! Orbyn installs exactly one tool, and only when the person clicks Install: the
//! pinned npm tarball is downloaded, checked against a SHA-512 digest, unpacked
//! under the Orbyn data directory and renamed into place. Nothing runs npm, no
//! package script runs, and no file is added to PATH. The platform tools
//! (`adb`, `emulator`, `xcrun`) are inspected, never installed.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine as _;
use flate2::read::GzDecoder;
use orbyn_contracts::{DeviceToolList, DeviceToolRow, DeviceToolState};
use sha2::{Digest, Sha512};
use tar::Archive;

use crate::{Devices, STDOUT_CAP, refusal};
use orbyn_util::error::{CoreError, Result};

/// The npm package Orbyn may install.
pub const PACKAGE: &str = "agent-device";
/// The only version this build installs; the tool list reports it.
pub const VERSION: &str = "0.21.44";
/// The registry tarball, pinned by version.
pub const TARBALL_URL: &str = "https://registry.npmjs.org/agent-device/-/agent-device-0.21.44.tgz";
/// The tarball's SHA-512, as npm publishes it. Never fetched beside the download.
pub const INTEGRITY: &str = "sha512-yVRFB30s9XY5sabyygMZUN6sM/k7G6o/bO4PomwhqZKhNYp+7PHr0JHsSudNKY4ixR+mK/o+MAXid/Xw1xvXKQ==";

pub const INSTALL_BUSY_MESSAGE: &str = "Another agent-device install is already running.";
pub const INSTALL_FAILED_MESSAGE: &str = "agent-device could not be installed. Try again.";
pub const AGENT_DEVICE_NEEDS_NODE_MESSAGE: &str = "agent-device needs Node.js.";

/// The one root every tarball entry must sit under. npm packs a package's files
/// as `package/<path>`; the prefix is stripped when they are unpacked.
const ARCHIVE_ROOT: &str = "package";
const DOWNLOAD_CAP: usize = 32 * 1024 * 1024;
const UNPACKED_CAP: u64 = 128 * 1024 * 1024;
const ENTRY_CAP: usize = 5000;
const INSTALL_TIMEOUT: Duration = Duration::from_secs(60);
const NODE_TIMEOUT: Duration = Duration::from_secs(5);

/// What one successful install produced: the pinned version now on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallOutcome {
    pub version: String,
}

impl Devices {
    /// The setup hub's tool rows: each platform tool this build inspects with the
    /// version it reports, then the optional `agent-device`. Resolving a platform
    /// tool is the same read the list and `tools_available` do; a tool that
    /// resolves is asked its version once, and an unreadable version stays absent.
    pub async fn tools(&self) -> DeviceToolList {
        let mut tools = Vec::new();
        for (id, source) in [
            ("adb", &self.tools.adb),
            ("emulator", &self.tools.emulator),
            ("xcrun", &self.tools.xcrun),
        ] {
            let tool = source.get();
            let version = match &tool {
                Some(tool) => self.installed_version(id, tool).await,
                None => None,
            };
            tools.push(DeviceToolRow {
                id: id.to_owned(),
                name: id.to_owned(),
                required: true,
                state: if tool.is_some() {
                    DeviceToolState::Ready
                } else {
                    DeviceToolState::Missing
                },
                version,
                note: None,
            });
        }

        let installed = self.agent_device_installed();
        let (state, note) = if !installed {
            (DeviceToolState::Missing, None)
        } else if self.node_works().await {
            (DeviceToolState::Ready, None)
        } else {
            (
                DeviceToolState::Failed,
                Some(AGENT_DEVICE_NEEDS_NODE_MESSAGE.to_owned()),
            )
        };
        tools.push(DeviceToolRow {
            id: PACKAGE.to_owned(),
            name: PACKAGE.to_owned(),
            // The platform's own tools gate Continue; agent-device is optional.
            required: false,
            state,
            version: installed.then(|| VERSION.to_owned()),
            note,
        });
        DeviceToolList {
            tools,
            checked_at: orbyn_util::util::now(),
        }
    }

    /// Installs the pinned tarball under `<data_dir>/devices/agent-device/<version>`.
    /// Already present is success. The tarball is fully downloaded and verified
    /// before any directory or file is written, and a failed unpack removes its
    /// temporary directory. `base_url_override` is the tests' local listener; the
    /// production path is always [`TARBALL_URL`], which is HTTPS.
    pub async fn install(&self, base_url_override: Option<&str>) -> Result<InstallOutcome> {
        if self.installing.swap(true, Ordering::SeqCst) {
            return Err(install_busy());
        }
        let _installing = Installing(&self.installing);
        if self.agent_device_installed() {
            return Ok(InstallOutcome {
                version: VERSION.to_owned(),
            });
        }

        let url = tarball_url(self.install_base_url_override(base_url_override))?;
        let body = self.download(&url).await?;
        if !integrity_matches(&body, self.expected_integrity()) {
            return Err(install_failed());
        }

        let root = self.agent_device_root();
        std::fs::create_dir_all(&root).map_err(|_| install_failed())?;
        let temporary = root.join(format!(".tmp-{}", orbyn_util::util::new_id()));
        std::fs::create_dir(&temporary).map_err(|_| install_failed())?;
        let _cleanup = TempInstallDir(temporary.clone());
        unpack(&body, &temporary)?;

        let target = self.agent_device_version_dir();
        match std::fs::rename(&temporary, &target) {
            Ok(()) => {}
            // A directory that appeared between the check and the rename is the
            // same install; the files are already where they belong.
            Err(_) if target.is_dir() => {}
            Err(_) => return Err(install_failed()),
        }
        Ok(InstallOutcome {
            version: VERSION.to_owned(),
        })
    }

    /// Debug builds only: a route test may set the listener on the service; the route
    /// still passes `None`, and a production build has neither the field nor the method.
    #[cfg(debug_assertions)]
    pub fn with_install_base_url(mut self, base_url: Option<String>) -> Self {
        self.install_base_url = base_url;
        self
    }

    fn install_base_url_override<'a>(
        &'a self,
        base_url_override: Option<&'a str>,
    ) -> Option<&'a str> {
        #[cfg(debug_assertions)]
        {
            base_url_override.or(self.install_base_url.as_deref())
        }
        #[cfg(not(debug_assertions))]
        {
            base_url_override
        }
    }

    fn agent_device_root(&self) -> PathBuf {
        self.data_dir.join("devices").join(PACKAGE)
    }

    fn agent_device_version_dir(&self) -> PathBuf {
        self.agent_device_root().join(VERSION)
    }

    fn agent_device_installed(&self) -> bool {
        std::fs::symlink_metadata(self.agent_device_version_dir())
            .is_ok_and(|meta| meta.file_type().is_dir())
    }

    async fn node_works(&self) -> bool {
        let Some(node) = self.node.get() else {
            return false;
        };
        match self
            .run_tool(&node, &["--version".to_owned()], NODE_TIMEOUT, STDOUT_CAP)
            .await
        {
            Ok(output) => output.status.success(),
            Err(_) => false,
        }
    }

    async fn download(&self, url: &str) -> Result<Vec<u8>> {
        let client = reqwest::Client::builder()
            // Any redirect is a refusal: the pin names one host and one scheme.
            .redirect(reqwest::redirect::Policy::none())
            .timeout(INSTALL_TIMEOUT)
            .build()
            .map_err(|_| install_failed())?;
        let response = client.get(url).send().await.map_err(|_| install_failed())?;
        if !response.status().is_success() {
            return Err(install_failed());
        }
        if response
            .content_length()
            .is_some_and(|length| length > DOWNLOAD_CAP as u64)
        {
            return Err(install_failed());
        }
        let mut response = response;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| install_failed())? {
            if body.len().saturating_add(chunk.len()) > DOWNLOAD_CAP {
                return Err(install_failed());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    fn expected_integrity(&self) -> &str {
        #[cfg(test)]
        {
            if let Some(integrity) = &self.integrity {
                return integrity;
            }
        }
        INTEGRITY
    }
}

/// Releases the one-install slot on every exit path, including a dropped future.
struct Installing<'a>(&'a AtomicBool);

impl Drop for Installing<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Owns the unpack directory until the rename; removing it removes a partial
/// unpack and anything a refused archive left beside it.
struct TempInstallDir(PathBuf);

impl Drop for TempInstallDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tarball_url(base_url_override: Option<&str>) -> Result<String> {
    match base_url_override {
        None => Ok(TARBALL_URL.to_owned()),
        Some(base) => {
            if !(base.starts_with("http://") || base.starts_with("https://")) {
                return Err(install_failed());
            }
            Ok(format!(
                "{}/agent-device/-/agent-device-{VERSION}.tgz",
                base.trim_end_matches('/')
            ))
        }
    }
}

fn integrity_matches(body: &[u8], expected: &str) -> bool {
    let Some(encoded) = expected.strip_prefix("sha512-") else {
        return false;
    };
    let Ok(expected) = base64::engine::general_purpose::STANDARD.decode(encoded) else {
        return false;
    };
    let digest = Sha512::digest(body);
    constant_time_eq(digest.as_slice(), &expected)
}

/// A digest length is public; this makes the comparison itself independent of
/// where the first differing byte is.
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |difference, (left, right)| difference | (left ^ right))
        == 0
}

/// Unpacks only the tarball's `package/` tree into `destination`: regular files and
/// directories, bounded in count and total size. Links and device entries are
/// refused, as are absolute paths and any `..`.
fn unpack(body: &[u8], destination: &Path) -> Result<()> {
    let decoder = GzDecoder::new(body);
    let mut archive = Archive::new(decoder);
    let entries = archive.entries().map_err(|_| install_failed())?;
    let mut count = 0usize;
    let mut total = 0u64;
    for entry in entries {
        let mut entry = entry.map_err(|_| install_failed())?;
        count += 1;
        if count > ENTRY_CAP {
            return Err(install_failed());
        }
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            return Err(install_failed());
        }
        let path = entry.path().map_err(|_| install_failed())?;
        let relative = package_relative(path.as_ref()).ok_or_else(install_failed)?;
        let size = entry.header().size().map_err(|_| install_failed())?;
        total = total
            .checked_add(size)
            .filter(|total| *total <= UNPACKED_CAP)
            .ok_or_else(install_failed)?;
        if kind.is_dir() {
            if !relative.as_os_str().is_empty() {
                std::fs::create_dir_all(destination.join(&relative))
                    .map_err(|_| install_failed())?;
            }
            continue;
        }
        if relative.as_os_str().is_empty() {
            return Err(install_failed());
        }
        let path = destination.join(&relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| install_failed())?;
        }
        let mut file = std::fs::File::create(&path).map_err(|_| install_failed())?;
        let written = std::io::copy(&mut entry, &mut file).map_err(|_| install_failed())?;
        if written != size {
            return Err(install_failed());
        }
    }
    Ok(())
}

/// The path below `package/`, or `None` for an absolute path, a `..`, a Windows
/// prefix or anything outside that one root. The returned path holds only normal
/// components, so joining it cannot leave the destination.
fn package_relative(path: &Path) -> Option<PathBuf> {
    let mut components = path.components();
    match components.next()? {
        Component::Normal(first) if first.to_str() == Some(ARCHIVE_ROOT) => {}
        _ => return None,
    }
    let mut relative = PathBuf::new();
    for component in components {
        match component {
            Component::Normal(part) => relative.push(part),
            _ => return None,
        }
    }
    Some(relative)
}

fn install_busy() -> CoreError {
    refusal(409, "install_busy", INSTALL_BUSY_MESSAGE)
}

fn install_failed() -> CoreError {
    refusal(502, "install_failed", INSTALL_FAILED_MESSAGE)
}

#[cfg(test)]
#[path = "agent_device_tests.rs"]
mod tests;
