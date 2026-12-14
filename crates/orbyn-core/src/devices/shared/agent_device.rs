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

use crate::devices::{Devices, STDOUT_CAP, refusal};
use crate::error::{CoreError, Result};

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
            checked_at: crate::util::now(),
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
        let temporary = root.join(format!(".tmp-{}", crate::util::new_id()));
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
mod tests {
    use std::io::Write as _;
    use std::sync::Arc;

    use flate2::Compression;
    use flate2::write::GzEncoder;
    use tar::{Builder, EntryType, Header};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::Notify;

    use super::*;
    use crate::devices::{Timeouts, Tool};
    use crate::testing::TempDir;

    #[derive(Clone, Default)]
    struct Reply {
        body: Vec<u8>,
        declared: Option<u64>,
        status: Option<u16>,
        location: Option<String>,
        started: Option<Arc<Notify>>,
        release: Option<Arc<Notify>>,
    }

    struct TestServer {
        base: String,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    async fn serve(reply: Reply) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let reply = reply.clone();
                tokio::spawn(async move {
                    let mut request = [0u8; 4096];
                    let _ = socket.read(&mut request).await;
                    if let Some(started) = reply.started {
                        started.notify_one();
                    }
                    if let Some(release) = reply.release {
                        release.notified().await;
                    }
                    let status = reply.status.unwrap_or(200);
                    let length = reply.declared.unwrap_or(reply.body.len() as u64);
                    let reason = if status == 302 { "Found" } else { "OK" };
                    let mut header = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Length: {length}\r\nConnection: close\r\n"
                    );
                    if let Some(location) = &reply.location {
                        header.push_str(&format!("Location: {location}\r\n"));
                    }
                    header.push_str("\r\n");
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(&reply.body).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        TestServer { base, task }
    }

    fn test_devices(data_dir: &Path, node: Option<Tool>) -> Devices {
        Devices::for_tests(
            crate::devices::Tools::default(),
            Timeouts::default(),
            None,
            data_dir.to_owned(),
            node,
        )
    }

    fn node_tool() -> Tool {
        Tool {
            program: crate::host::process::resolve("node")
                .expect("node is installed for the device tests")
                .program,
            prefix: Vec::new(),
        }
    }

    fn missing_node_tool(data_dir: &Path) -> Tool {
        Tool {
            program: data_dir.join("no-node-here"),
            prefix: Vec::new(),
        }
    }

    fn expected_integrity(body: &[u8]) -> String {
        format!(
            "sha512-{}",
            base64::engine::general_purpose::STANDARD.encode(Sha512::digest(body))
        )
    }

    fn data_dir(dir: &TempDir) -> PathBuf {
        dir.path().join("data")
    }

    fn version_dir(data_dir: &Path) -> PathBuf {
        data_dir.join("devices").join(PACKAGE).join(VERSION)
    }

    fn assert_no_install(data_dir: &Path) {
        let root = data_dir.join("devices").join(PACKAGE);
        if let Ok(entries) = std::fs::read_dir(&root) {
            let names: Vec<String> = entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            assert!(
                !names.iter().any(|name| name.starts_with(".tmp-")),
                "a temporary unpack was left: {names:?}"
            );
            assert!(
                !version_dir(data_dir).exists(),
                "a version directory was written"
            );
        }
    }

    fn assert_install_failed(error: CoreError) {
        assert_eq!(error.status(), 502);
        assert_eq!(error.code(), "install_failed");
        assert_eq!(error.public_message(), INSTALL_FAILED_MESSAGE);
    }

    type Encoder = GzEncoder<Vec<u8>>;

    fn tarball(build: impl FnOnce(&mut Builder<Encoder>)) -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = Builder::new(encoder);
        build(&mut builder);
        builder.into_inner().unwrap().finish().unwrap()
    }

    fn append_file(builder: &mut Builder<Encoder>, path: &str, data: &[u8]) {
        let mut header = Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(EntryType::Regular);
        builder.append_data(&mut header, path, data).unwrap();
    }

    fn append_directory(builder: &mut Builder<Encoder>, path: &str) {
        let mut header = Header::new_gnu();
        header.set_size(0);
        header.set_mode(0o755);
        header.set_entry_type(EntryType::Directory);
        builder
            .append_data(&mut header, path, std::io::empty())
            .unwrap();
    }

    /// A header whose stored name bypasses the builder's own path checks, so the
    /// service's refusal is the thing under test.
    fn append_raw(
        builder: &mut Builder<Encoder>,
        name: &str,
        kind: EntryType,
        link: Option<&str>,
        data: &[u8],
    ) {
        assert!(name.len() <= 100, "the test name fits one tar header");
        let mut header = Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(kind);
        if let Some(link) = link {
            header.set_link_name(link).unwrap();
        }
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_cksum();
        builder.append(&header, data).unwrap();
    }

    fn good_tarball() -> Vec<u8> {
        tarball(|builder| {
            append_directory(builder, "package/");
            append_file(
                builder,
                "package/package.json",
                br#"{"name":"agent-device"}"#,
            );
            append_file(
                builder,
                "package/bin/agent-device.mjs",
                b"console.log('agent-device');\n",
            );
            append_file(builder, "package/lib/agent.js", b"export const name = 1;\n");
        })
    }

    async fn install_bytes(
        body: Vec<u8>,
    ) -> (
        TempDir,
        std::result::Result<InstallOutcome, CoreError>,
        PathBuf,
    ) {
        let dir = TempDir::new();
        let data = data_dir(&dir);
        let server = serve(Reply {
            body: body.clone(),
            declared: None,
            ..Reply::default()
        })
        .await;
        let mut devices = test_devices(&data, None);
        devices.integrity = Some(expected_integrity(&body));
        let result = devices.install(Some(&server.base)).await;
        (dir, result, data)
    }

    #[tokio::test]
    async fn a_verified_tarball_is_unpacked_under_the_pinned_version_and_status_reads_node() {
        let body = good_tarball();
        let dir = TempDir::new();
        let data = data_dir(&dir);
        let server = serve(Reply {
            body: body.clone(),
            declared: None,
            ..Reply::default()
        })
        .await;
        let mut devices = test_devices(&data, Some(node_tool()));
        devices.integrity = Some(expected_integrity(&body));

        let outcome = devices.install(Some(&server.base)).await.unwrap();
        assert_eq!(outcome.version, VERSION);
        let installed = version_dir(&data);
        assert_eq!(
            std::fs::read(installed.join("package.json")).unwrap(),
            br#"{"name":"agent-device"}"#
        );
        assert_eq!(
            std::fs::read(installed.join("bin/agent-device.mjs")).unwrap(),
            b"console.log('agent-device');\n"
        );
        assert_eq!(
            std::fs::read(installed.join("lib/agent.js")).unwrap(),
            b"export const name = 1;\n"
        );
        let root = data.join("devices").join(PACKAGE);
        assert!(!root.read_dir().unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".tmp-")
        }));

        let tools = devices.tools().await;
        let agent = tools.tools.iter().find(|tool| tool.id == PACKAGE).unwrap();
        assert!(!agent.required);
        assert_eq!(agent.state, DeviceToolState::Ready);
        assert_eq!(agent.version.as_deref(), Some(VERSION));
        assert_eq!(agent.note, None);
    }

    #[tokio::test]
    async fn an_installed_agent_device_without_node_is_failed_with_the_plain_note() {
        let dir = TempDir::new();
        let data = data_dir(&dir);
        std::fs::create_dir_all(version_dir(&data)).unwrap();
        let devices = test_devices(&data, Some(missing_node_tool(&data)));

        let tools = devices.tools().await;
        let agent = tools.tools.iter().find(|tool| tool.id == PACKAGE).unwrap();
        assert_eq!(agent.state, DeviceToolState::Failed);
        assert_eq!(agent.version.as_deref(), Some(VERSION));
        assert_eq!(agent.note.as_deref(), Some(AGENT_DEVICE_NEEDS_NODE_MESSAGE));
    }

    #[tokio::test]
    async fn a_wrong_integrity_refuses_before_anything_is_written() {
        let body = good_tarball();
        let dir = TempDir::new();
        let data = data_dir(&dir);
        let server = serve(Reply {
            body,
            declared: None,
            ..Reply::default()
        })
        .await;
        // No test digest: the production pin is compared, and this tarball is not it.
        let devices = test_devices(&data, None);
        let error = devices.install(Some(&server.base)).await.unwrap_err();
        assert_install_failed(error);
        assert_no_install(&data);
    }

    #[tokio::test]
    async fn a_redirect_is_refused_and_never_followed() {
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_base = format!("http://{}", target.local_addr().unwrap());
        let contacted = Arc::new(AtomicBool::new(false));
        let target_contacted = contacted.clone();
        let target_task = tokio::spawn(async move {
            if target.accept().await.is_ok() {
                target_contacted.store(true, Ordering::SeqCst);
            }
        });
        let server = serve(Reply {
            status: Some(302),
            location: Some(format!("{target_base}/evil.tgz")),
            ..Reply::default()
        })
        .await;
        let dir = TempDir::new();
        let data = data_dir(&dir);
        let devices = test_devices(&data, None);
        let error = devices.install(Some(&server.base)).await.unwrap_err();
        assert_install_failed(error);
        assert_no_install(&data);
        assert!(
            !contacted.load(Ordering::SeqCst),
            "the redirect's target was contacted"
        );
        target_task.abort();
    }

    #[tokio::test]
    async fn a_parent_directory_entry_is_refused() {
        let body = tarball(|builder| {
            append_raw(builder, "package/../x", EntryType::Regular, None, b"escape");
        });
        let (dir, result, data) = install_bytes(body).await;
        assert_install_failed(result.unwrap_err());
        assert_no_install(&data);
        drop(dir);
    }

    #[tokio::test]
    async fn a_symlink_entry_is_refused() {
        let body = tarball(|builder| {
            append_raw(
                builder,
                "package/link",
                EntryType::Symlink,
                Some("package/target"),
                b"",
            );
        });
        let (dir, result, data) = install_bytes(body).await;
        assert_install_failed(result.unwrap_err());
        assert_no_install(&data);
        drop(dir);
    }

    #[tokio::test]
    async fn an_entry_outside_package_is_refused() {
        let body = tarball(|builder| {
            append_raw(
                builder,
                "other/file.js",
                EntryType::Regular,
                None,
                b"outside",
            );
        });
        let (dir, result, data) = install_bytes(body).await;
        assert_install_failed(result.unwrap_err());
        assert_no_install(&data);
        drop(dir);
    }

    #[tokio::test]
    async fn a_body_over_the_download_cap_is_refused() {
        let dir = TempDir::new();
        let data = data_dir(&dir);
        let server = serve(Reply {
            body: Vec::new(),
            declared: Some(DOWNLOAD_CAP as u64 + 1),
            ..Reply::default()
        })
        .await;
        let devices = test_devices(&data, None);
        let error = devices.install(Some(&server.base)).await.unwrap_err();
        assert_install_failed(error);
        assert_no_install(&data);
    }

    #[tokio::test]
    async fn a_second_install_of_the_same_version_is_idempotent() {
        let body = good_tarball();
        let dir = TempDir::new();
        let data = data_dir(&dir);
        let server = serve(Reply {
            body: body.clone(),
            declared: None,
            ..Reply::default()
        })
        .await;
        let mut devices = test_devices(&data, None);
        devices.integrity = Some(expected_integrity(&body));
        assert_eq!(
            devices.install(Some(&server.base)).await.unwrap().version,
            VERSION
        );

        // The second call must not reach the network: this address has no listener.
        let second = devices.install(Some("http://127.0.0.1:9")).await.unwrap();
        assert_eq!(second.version, VERSION);
        assert!(version_dir(&data).join("bin/agent-device.mjs").is_file());
        let root = data.join("devices").join(PACKAGE);
        assert!(!root.read_dir().unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".tmp-")
        }));
    }

    #[tokio::test]
    async fn a_concurrent_install_is_refused_with_409_and_the_fixed_sentence() {
        let body = good_tarball();
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let server = serve(Reply {
            body: body.clone(),
            declared: None,
            started: Some(started.clone()),
            release: Some(release.clone()),
            ..Reply::default()
        })
        .await;
        let dir = TempDir::new();
        let data = data_dir(&dir);
        let mut devices = test_devices(&data, None);
        devices.integrity = Some(expected_integrity(&body));
        let devices = Arc::new(devices);

        let first = {
            let devices = devices.clone();
            let base = server.base.clone();
            tokio::spawn(async move { devices.install(Some(&base)).await })
        };
        tokio::time::timeout(Duration::from_secs(5), started.notified())
            .await
            .expect("the first install never reached the listener");

        let error = devices.install(Some(&server.base)).await.unwrap_err();
        assert_eq!(error.status(), 409);
        assert_eq!(error.code(), "install_busy");
        assert_eq!(error.public_message(), INSTALL_BUSY_MESSAGE);

        release.notify_one();
        let outcome = first.await.unwrap().unwrap();
        assert_eq!(outcome.version, VERSION);
        assert!(version_dir(&data).join("package.json").is_file());
    }

    #[tokio::test]
    async fn an_archive_over_the_entry_cap_is_refused() {
        let body = tarball(|builder| {
            for at in 0..=ENTRY_CAP {
                append_file(builder, &format!("package/f{at}"), b"");
            }
        });
        let (dir, result, data) = install_bytes(body).await;
        assert_install_failed(result.unwrap_err());
        assert_no_install(&data);
        drop(dir);
    }

    #[tokio::test]
    async fn an_archive_over_the_unpacked_cap_is_refused() {
        // Only the header: the service reads the declared size and refuses before
        // it asks for the entry's body.
        let mut header = Header::new_gnu();
        header.set_size(UNPACKED_CAP + 1);
        header.set_mode(0o644);
        header.set_entry_type(EntryType::Regular);
        header.as_mut_bytes()[.."package/huge".len()].copy_from_slice(b"package/huge");
        header.set_cksum();
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(header.as_bytes()).unwrap();
        let body = encoder.finish().unwrap();

        let (dir, result, data) = install_bytes(body).await;
        assert_install_failed(result.unwrap_err());
        assert_no_install(&data);
        drop(dir);
    }

    #[tokio::test]
    async fn the_production_url_is_https() {
        assert!(TARBALL_URL.starts_with("https://"));
        assert_eq!(
            tarball_url(None).unwrap(),
            "https://registry.npmjs.org/agent-device/-/agent-device-0.21.44.tgz"
        );
        assert_install_failed(tarball_url(Some("ftp://127.0.0.1")).unwrap_err());
    }
}
