use std::io::Write as _;
use std::sync::Arc;

use flate2::Compression;
use flate2::write::GzEncoder;
use tar::{Builder, EntryType, Header};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;

use super::*;
use crate::{Timeouts, Tool};
use orbyn_util::testing::TempDir;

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
        crate::Tools::default(),
        Timeouts::default(),
        None,
        data_dir.to_owned(),
        node,
    )
}

fn node_tool() -> Tool {
    Tool {
        program: orbyn_host::process::resolve("node")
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
