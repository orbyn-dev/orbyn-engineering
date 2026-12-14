//! Real page runner -> immutable file -> verifier Evidence -> Flow. No provider or native browser.
use crate::crew::browser::{BrowserHost, HostFailure, PageHost, PageReport, PageRequest};
use crate::crew::checks::{Site, run_check_with};
use crate::crew::tests::flow::run_page::built_noting;
use crate::crew::tests::review::support::arc;
use crate::crew::tests::support::harness::{brief, world};
use crate::testing::TempDir;
use async_trait::async_trait;
use orbyn_contracts::{ArtifactKind, CheckOutcome, CrewCheck};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn png(shade: u8) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([shade, shade, shade, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}
static FIRST: LazyLock<Vec<u8>> = LazyLock::new(|| png(0));
static SECOND: LazyLock<Vec<u8>> = LazyLock::new(|| png(255));
struct Captures(Mutex<Vec<Vec<u8>>>);
#[async_trait]
impl BrowserHost for Captures {
    async fn page(&self, _: PageRequest) -> Result<PageReport, HostFailure> {
        let mut images = self.0.lock().unwrap();
        let png = if images.len() > 1 {
            images.remove(0)
        } else {
            images[0].clone()
        };
        Ok(PageReport {
            status: 200,
            png: Some(png),
            ..PageReport::default()
        })
    }
}
fn host() -> Arc<dyn BrowserHost> {
    Arc::new(Captures(Mutex::new(vec![FIRST.to_vec(), SECOND.to_vec()])))
}
fn digest(bytes: &[u8]) -> String {
    crate::util::hex(&Sha256::digest(bytes))
}

#[tokio::test]
async fn a_real_capture_reaches_evidence_and_flow_without_content_or_key_text() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    w.core.set_browser_host(Some(host()));
    let proves = "private screenshot check meaning";
    let url = "http://127.0.0.1:1/";
    let (reply, error) = w.start(
        brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
        json!({ "checks": [{ "id": "chk-shot", "kind": "screenshot_only", "params": { "url": url }, "proves": proves }], "protected_paths": [] })
    ).await;
    assert!(!error, "{reply}");
    let id = reply["task"].as_str().unwrap();
    w.until_state(id, "passed").await;
    let view = w.core.crew_flow_task_artifacts(id).await.unwrap();
    let row = view.checks.iter().find(|row| row.id == "chk-shot").unwrap();
    assert_eq!(row.artifacts.len(), 1);
    let artifact = &row.artifacts[0];
    assert_eq!(artifact.kind, ArtifactKind::Screenshot);
    assert_eq!(artifact.name.as_deref(), Some("Page capture"));
    assert_eq!(artifact.hash, format!("sha256:{}", digest(&FIRST)));
    let directory = w.core.crew_page_evidence_dir(id);
    assert_eq!(
        std::fs::read(
            directory
                .join("objects")
                .join(format!("{}.png", digest(&FIRST)))
        )
        .unwrap(),
        FIRST.as_slice()
    );
    let evidence = w.core.store.crew_evidence(id).unwrap();
    let stored = evidence
        .iter()
        .find(|row| row.check.as_str() == "chk-shot")
        .unwrap();
    assert_eq!(stored.artifacts[0].hash.as_str(), artifact.hash);
    assert!(view.finished);
    assert_eq!(row.proves.as_deref(), Some(proves));
    assert!(
        row.label
            .as_deref()
            .is_some_and(|label| !label.contains(url)),
        "{row:?}"
    );
    let text = serde_json::to_string(&view).unwrap();
    for withheld in [
        url,
        "\"png_base64\"",
        directory.to_str().unwrap(),
        stored.id.as_str(),
        "\"command\"",
        "\"excerpt\"",
    ] {
        assert!(!text.contains(withheld), "Flow leaked {withheld}");
    }
}

async fn capture(
    directory: &std::path::Path,
    host: Arc<dyn BrowserHost>,
) -> crate::crew::checks::Ran {
    let check: CrewCheck = serde_json::from_value(json!({ "id": "chk-shot", "kind": "screenshot_only", "params": { "url": "http://127.0.0.1:1/" }, "proves": "private" })).unwrap();
    let site = Site {
        worktree: directory,
        deadline: Instant::now() + Duration::from_secs(10),
        base: None,
    };
    let page = PageHost {
        host,
        evidence: directory.to_path_buf(),
    };
    run_check_with(&check, &site, Some(&page)).await
}

#[tokio::test]
async fn retries_keep_both_byte_versions_and_another_task_has_its_own_files() {
    let tree = TempDir::new();
    let directory = tree.path().join("task-one");
    std::fs::create_dir(&directory).unwrap();
    let host = host();
    let first = capture(&directory, host.clone()).await;
    let second = capture(&directory, host.clone()).await;
    let repeated = capture(&directory, host).await;
    assert_eq!(first.artifacts.len(), 1);
    assert_eq!(second.artifacts.len(), 1);
    assert_ne!(first.artifacts[0].hash, second.artifacts[0].hash);
    assert_eq!(second.artifacts, repeated.artifacts);
    let objects = directory.join("objects");
    assert_eq!(
        std::fs::read(objects.join(format!("{}.png", digest(&FIRST)))).unwrap(),
        FIRST.as_slice()
    );
    assert_eq!(
        std::fs::read(objects.join(format!("{}.png", digest(&SECOND)))).unwrap(),
        SECOND.as_slice()
    );
    assert_eq!(
        std::fs::read_dir(&objects).unwrap().count(),
        2,
        "no staging files remain"
    );
    let other = tree.path().join("task-two");
    std::fs::create_dir(&other).unwrap();
    let captured = capture(&other, self::host()).await;
    assert_eq!(captured.artifacts, first.artifacts);
    assert_eq!(std::fs::read_dir(other.join("objects")).unwrap().count(), 1);
    assert!(
        !other
            .join("objects")
            .join(format!("{}.png", digest(&SECOND)))
            .exists()
    );
}

#[tokio::test]
async fn a_failed_write_or_corrupt_existing_object_never_claims_a_saved_image() {
    let tree = TempDir::new();
    let objects = tree.path().join("objects");
    std::fs::write(&objects, b"not a directory").unwrap();
    let failed = capture(tree.path(), host()).await;
    assert_eq!(failed.outcome, CheckOutcome::Error);
    assert!(failed.artifacts.is_empty());
    std::fs::remove_file(&objects).unwrap();
    std::fs::create_dir(&objects).unwrap();
    let corrupt = objects.join(format!("{}.png", digest(&FIRST)));
    std::fs::write(&corrupt, b"wrong bytes").unwrap();
    let failed = capture(tree.path(), host()).await;
    assert_eq!(failed.outcome, CheckOutcome::Error);
    assert!(failed.artifacts.is_empty());
    assert_eq!(
        std::fs::read(corrupt).unwrap(),
        b"wrong bytes",
        "never overwrite an existing object"
    );
    assert_eq!(
        std::fs::read_dir(objects).unwrap().count(),
        1,
        "failed writes clean their own staging file"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn keep_refuses_when_objects_is_a_symlink_to_a_directory() {
    let tree = TempDir::new();
    let target = tree.path().join("elsewhere");
    std::fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, tree.path().join("objects")).unwrap();
    let failed = capture(tree.path(), host()).await;
    assert_eq!(failed.outcome, CheckOutcome::Error);
    assert!(failed.artifacts.is_empty());
    assert!(failed.log.contains("not an owned directory"), "{failed:?}");
    assert_eq!(
        std::fs::read_dir(&target).unwrap().count(),
        0,
        "no file written through the symlink"
    );
}

#[tokio::test]
async fn a_persons_page_rerun_keeps_its_files_out_of_verification_proof() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    w.core.set_browser_host(Some(host()));
    let (reply, error) = w.start(
        brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
        json!({ "checks": [{ "id": "chk-shot", "kind": "screenshot_only",
            "params": { "url": "http://127.0.0.1:1/" }, "proves": "private screenshot check" }], "protected_paths": [] })
    ).await;
    assert!(!error, "{reply}");
    let id = reply["task"].as_str().unwrap();
    w.until_state(id, "passed").await;
    let worker = w.worker(id);
    w.until("the worker is idle", |w| {
        w.core
            .store
            .thread(&worker)
            .is_ok_and(|t| t.active_run.is_none())
    })
    .await;
    let before = serde_json::to_string(&(
        w.core.store.crew_evidence(id).unwrap(),
        w.core.store.crew_gates(id).unwrap(),
    ))
    .unwrap();
    let verification = w.core.crew_flow_task_artifacts(id).await.unwrap();
    let done = w.core.crew_rerun_checks(id, None, "user").await.unwrap();
    assert_eq!((done.ran, done.passed, done.skipped), (1, 1, 0));
    let after = serde_json::to_string(&(
        w.core.store.crew_evidence(id).unwrap(),
        w.core.store.crew_gates(id).unwrap(),
    ))
    .unwrap();
    assert_eq!(
        before, after,
        "a person rerun changes no verification Evidence or Gates"
    );
    assert_eq!(
        verification,
        w.core.crew_flow_task_artifacts(id).await.unwrap()
    );
    let directory = w.core.crew_page_evidence_dir(id);
    assert_eq!(
        std::fs::read(
            directory
                .join("objects")
                .join(format!("{}.png", digest(&FIRST)))
        )
        .unwrap(),
        FIRST.as_slice()
    );
    assert_eq!(
        std::fs::read(
            directory
                .join("reruns/objects")
                .join(format!("{}.png", digest(&SECOND)))
        )
        .unwrap(),
        SECOND.as_slice()
    );
    assert!(
        !directory
            .join("objects")
            .join(format!("{}.png", digest(&SECOND)))
            .exists()
    );
}

/// A serve command that outlives the readiness probe. The fake host supplies the image, so the
/// page itself only has to answer; Windows has no `sleep`.
fn sleeper() -> &'static str {
    if cfg!(windows) {
        "powershell -NoProfile -Command \"Start-Sleep -Seconds 10\""
    } else {
        "sleep 10"
    }
}

/// Answers the readiness probe once, then stops listening.
async fn serve_once() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut chunk = [0_u8; 512];
            let _ = stream.read(&mut chunk).await;
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                .await;
        }
    });
    url
}

/// Each kept image says what it is: the page capture is a screenshot and the pixel difference is a
/// diff, not another screenshot (#2381).
#[tokio::test]
async fn the_pixel_difference_is_recorded_as_a_diff_and_the_capture_as_a_screenshot() {
    let tree = TempDir::new();
    std::fs::write(tree.path().join("base.png"), FIRST.as_slice()).unwrap();
    let check: CrewCheck = serde_json::from_value(json!({
        "id": "chk-vis", "kind": "visual_compare", "proves": "private",
        "params": { "frame": "home", "baseline": "base.png", "serve": sleeper(), "url": serve_once().await }
    }))
    .unwrap();
    let site = Site {
        worktree: tree.path(),
        deadline: Instant::now() + Duration::from_secs(60),
        base: None,
    };
    let page = PageHost {
        host: Arc::new(Captures(Mutex::new(vec![SECOND.to_vec()]))),
        evidence: tree.path().join("evidence"),
    };
    let ran = run_check_with(&check, &site, Some(&page)).await;
    assert_eq!(ran.outcome, CheckOutcome::Fail, "{ran:?}");
    assert_eq!(ran.artifacts.len(), 2, "{ran:?}");
    assert_eq!(ran.artifacts[0].kind, ArtifactKind::Screenshot);
    assert_eq!(
        ran.artifacts[0].name.as_ref().map(|name| name.as_str()),
        Some("Page capture")
    );
    assert_eq!(
        ran.artifacts[0].hash.as_str(),
        format!("sha256:{}", digest(&SECOND))
    );
    assert_eq!(ran.artifacts[1].kind, ArtifactKind::Diff);
    assert_eq!(
        ran.artifacts[1].name.as_ref().map(|name| name.as_str()),
        Some("Pixel difference")
    );
    let difference = ran.artifacts[1]
        .hash
        .as_str()
        .strip_prefix("sha256:")
        .unwrap();
    assert!(
        tree.path()
            .join("evidence/objects")
            .join(format!("{difference}.png"))
            .is_file(),
        "the difference image is kept"
    );
}

/// Prints the marker and then fails: two steps joined the way each host's shell joins them. The check
/// runs through [`crate::host::terminal::shell_command`], which is `cmd /C` on Windows, where `;` is
/// part of the echoed text rather than a separator.
#[cfg(not(windows))]
const FAILING_CHECK: &str = "echo check-output-marker; exit 3";
#[cfg(windows)]
const FAILING_CHECK: &str = "echo check-output-marker & exit /b 3";

#[tokio::test]
async fn a_failed_command_keeps_its_redacted_output_as_a_log_artifact() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    let (reply, error) = w.start(
        brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
        json!({ "checks": [{ "id": "chk-fail", "kind": "command",
            "params": { "run": FAILING_CHECK }, "proves": "It exits 0." }], "protected_paths": [] })
    ).await;
    assert!(!error, "{reply}");
    let id = reply["task"].as_str().unwrap();
    w.until("the failing check is recorded", |w| {
        w.core
            .store
            .crew_evidence(id)
            .is_ok_and(|rows| rows.iter().any(|row| row.check.as_str() == "chk-fail"))
    })
    .await;
    let view = w.core.crew_flow_task_artifacts(id).await.unwrap();
    let row = view.checks.iter().find(|row| row.id == "chk-fail").unwrap();
    assert_eq!(row.outcome, CheckOutcome::Fail);
    let log = row
        .artifacts
        .iter()
        .find(|artifact| artifact.kind == ArtifactKind::Log)
        .expect("a failed check names its output");
    assert_eq!(log.name.as_deref(), Some("Check output"));
    let hash = log.hash.strip_prefix("sha256:").unwrap();
    let kept = std::fs::read_to_string(
        w.core
            .crew_page_evidence_dir(id)
            .join("objects")
            .join(format!("{hash}.log")),
    )
    .unwrap();
    assert!(kept.contains("check-output-marker"), "{kept}");
    assert_eq!(digest(kept.as_bytes()), hash);
}

/// #3149: a task id is `sha256:` and a hex digest, and `:` is not a legal Windows file name character, so a
/// folder named by the id cannot be made there. Windows encodes the colon the way a worker home name is
/// encoded (`host::confine::codex::home_name`); POSIX keeps the id verbatim, so evidence already on disk stays
/// where the one function that names the folder looks. The folder is made and a file kept in it here, because
/// the filesystem is the judge, and the task id is read back out of the name the folder got.
#[tokio::test]
async fn a_task_id_names_an_evidence_folder_the_filesystem_accepts_and_the_id_survives() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    let digest = "0f5a8650e2b69865bc2649f4fa5a74cb81cff3847bd778b02860a172e02f184a";
    let id = format!("sha256:{digest}");
    let directory = w.core.crew_page_evidence_dir(&id);
    let name = directory
        .file_name()
        .and_then(|name| name.to_str())
        .expect("the folder has a name")
        .to_owned();

    // The filesystem itself is the judge: the folder and a kept file in it are made on this host.
    std::fs::create_dir_all(directory.join("objects")).expect("the evidence folder is made");
    std::fs::write(
        directory.join("objects").join("kept.png"),
        b"\x89PNG\r\n\x1a\n",
    )
    .expect("a file is kept in it");

    // What Windows refuses in a file name; the other targets allow these, so only their absence proves the fix.
    #[cfg(windows)]
    {
        for refused in [':', '<', '>', '"', '/', '\\', '|', '?', '*'] {
            assert!(
                !name.contains(refused),
                "the folder {name:?} holds {refused:?}"
            );
        }
        assert_eq!(
            name,
            format!("sha256%3A{digest}"),
            "Windows encodes the colon as `%3A`, as a worker home name does"
        );
    }
    // POSIX names the folder by the id itself, so the evidence already on disk is where it is read from.
    #[cfg(not(windows))]
    assert_eq!(name, id, "POSIX names the folder by the id itself");

    // Either way the id survives in the name: the whole id is there, so no hash family can be confused.
    assert_eq!(
        name.replace("%3A", ":"),
        id,
        "the task id is recovered from the folder's name"
    );
}
