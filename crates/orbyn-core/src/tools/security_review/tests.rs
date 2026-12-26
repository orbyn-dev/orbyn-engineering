//! Unit tests covering Fixtures R1–R5 for Private security review.

use super::*;
use crate::app::CoreConfig;
use crate::store::NewProject;
use crate::testing::TempDir;
use orbyn_contracts::SecurityFindingDisposition;
use rusqlite::params;

struct Fixture {
    core: Core,
    project_id: String,
    project_path: PathBuf,
    other_project_id: String,
    untrusted_project_id: String,
    _dir: TempDir,
}

fn git_ok(dir: &Path, args: &[&str]) {
    let out = run_git(dir, args).expect("git command");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_git_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git_ok(dir, &["init", "-b", "main"]);
    git_ok(dir, &["config", "user.email", "owner@example.com"]);
    git_ok(dir, &["config", "user.name", "Owner"]);
    std::fs::write(dir.join("README.md"), "# Demo\n").unwrap();
    git_ok(dir, &["add", "README.md"]);
    git_ok(dir, &["commit", "-m", "initial"]);
}

fn fixture() -> Fixture {
    let dir = TempDir::new();
    let config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    let core = Core::open(config).unwrap();
    // Ensure private security review tables exist even before migrations.rs wiring.
    core.store
        .writer_for_test()
        .execute_batch(include_str!(
            "../../../../orbyn-store/src/sql/private_security_reviews.sql"
        ))
        .unwrap();

    let p1 = dir.path().join("repo-alpha");
    let p2 = dir.path().join("repo-beta");
    let p3 = dir.path().join("repo-untrusted");
    init_git_repo(&p1);
    init_git_repo(&p2);
    init_git_repo(&p3);

    let proj1 = core
        .store
        .add_project(NewProject {
            path: &p1.to_string_lossy(),
            name: "alpha",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&proj1.id, "owner").unwrap();

    let proj2 = core
        .store
        .add_project(NewProject {
            path: &p2.to_string_lossy(),
            name: "beta",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&proj2.id, "owner").unwrap();

    let proj3 = core
        .store
        .add_project(NewProject {
            path: &p3.to_string_lossy(),
            name: "untrusted",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();

    Fixture {
        core,
        project_id: proj1.id,
        project_path: p1,
        other_project_id: proj2.id,
        untrusted_project_id: proj3.id,
        _dir: dir,
    }
}

/// R1: Two selected text changes, one omitted binary, one synthetic secret marker.
/// Preview matches exact redacted content; binary & raw secret never cross the boundary.
#[test]
fn r1_scope_preview_redacts_secrets_and_omits_binaries_and_oversized() {
    let f = fixture();
    let secret = format!("sk-{}", "a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p6q7r8s9t0");
    std::fs::write(
        f.project_path.join("a.ts"),
        format!("export const token = \"{secret}\";\n"),
    )
    .unwrap();
    std::fs::write(
        f.project_path.join("b.ts"),
        "export const greet = (name: string) => `hello ${name}`;\n",
    )
    .unwrap();
    std::fs::write(
        f.project_path.join("unselected.ts"),
        "export const x = 1;\n",
    )
    .unwrap();
    std::fs::write(
        f.project_path.join("asset.bin"),
        b"\x89PNG\r\n\x1a\n\x00\x01\x02",
    )
    .unwrap();
    std::fs::write(
        f.project_path.join("huge.txt"),
        "a".repeat(MAX_FILE_BYTES + 64),
    )
    .unwrap();

    let preview = preview_scope(
        &f.core,
        &f.project_id,
        &["a.ts".into(), "b.ts".into(), "asset.bin".into()],
    )
    .unwrap();

    assert_eq!(
        preview.available_files,
        vec!["a.ts", "b.ts", "unselected.ts"]
    );
    assert_eq!(preview.selected_files.len(), 2);

    let file_a = preview
        .selected_files
        .iter()
        .find(|p| p.path == "a.ts")
        .unwrap();
    assert!(
        !file_a.redacted_preview.contains(&secret),
        "raw secret must never appear in preview"
    );
    assert!(file_a.redacted_preview.contains("[hidden:"));
    assert!(file_a.redacted_count >= 1);

    let omitted_map: BTreeMap<_, _> = preview
        .omitted_files
        .iter()
        .map(|o| (o.path.as_str(), o.reason.as_str()))
        .collect();
    assert_eq!(omitted_map.get("asset.bin"), Some(&"Binary file excluded"));
    assert_eq!(
        omitted_map.get("huge.txt"),
        Some(&"Exceeds 128 KiB per-file limit")
    );
    assert_eq!(omitted_map.get("unselected.ts"), Some(&"Not selected"));
}

/// R2: Empty selection, untrusted project, unconfirmed, stale digest, and duplicate idempotency.
#[test]
fn r2_rejects_unconfirmed_empty_untrusted_stale_digest_and_deduplicates_idempotency() {
    let f = fixture();
    std::fs::write(f.project_path.join("clean.ts"), "export const ok = true;\n").unwrap();

    // Untrusted project is blocked.
    assert!(matches!(
        preview_scope(&f.core, &f.untrusted_project_id, &[]),
        Err(CoreError::FolderUntrusted)
    ));

    let preview = preview_scope(&f.core, &f.project_id, &["clean.ts".into()]).unwrap();

    // Unconfirmed request rejected.
    assert!(matches!(
        run_private_review(
            &f.core,
            &StartSecurityReviewRequest {
                project_id: f.project_id.clone(),
                selected_paths: vec!["clean.ts".into()],
                snapshot_digest: preview.snapshot_digest.clone(),
                confirmed: false,
                idempotency_key: "key-unconfirmed".into(),
            }
        ),
        Err(CoreError::Invalid(_))
    ));

    // Empty selection rejected.
    assert!(matches!(
        run_private_review(
            &f.core,
            &StartSecurityReviewRequest {
                project_id: f.project_id.clone(),
                selected_paths: vec![],
                snapshot_digest: preview.snapshot_digest.clone(),
                confirmed: true,
                idempotency_key: "key-empty".into(),
            }
        ),
        Err(CoreError::Invalid(_))
    ));

    // Stale snapshot digest rejected with 409 Stale.
    assert!(matches!(
        run_private_review(
            &f.core,
            &StartSecurityReviewRequest {
                project_id: f.project_id.clone(),
                selected_paths: vec!["clean.ts".into()],
                snapshot_digest: "deadbeef".into(),
                confirmed: true,
                idempotency_key: "key-stale".into(),
            }
        ),
        Err(CoreError::Stale(_))
    ));

    // Valid confirmed submission succeeds once; duplicate idempotency key returns same report.
    let req = StartSecurityReviewRequest {
        project_id: f.project_id.clone(),
        selected_paths: vec!["clean.ts".into()],
        snapshot_digest: preview.snapshot_digest,
        confirmed: true,
        idempotency_key: "key-once".into(),
    };
    let first = run_private_review(&f.core, &req).unwrap();
    let second = run_private_review(&f.core, &req).unwrap();
    assert_eq!(first.id, second.id);
    assert_eq!(list_reports(&f.core, &f.project_id).unwrap().len(), 1);
}

/// R3: Completed empty report vs findings report.
#[test]
fn r3_completed_empty_report_and_findings_report() {
    let f = fixture();
    std::fs::write(f.project_path.join("safe.ts"), "export const n = 42;\n").unwrap();
    let preview_clean = preview_scope(&f.core, &f.project_id, &["safe.ts".into()]).unwrap();
    let clean_report = run_private_review(
        &f.core,
        &StartSecurityReviewRequest {
            project_id: f.project_id.clone(),
            selected_paths: vec!["safe.ts".into()],
            snapshot_digest: preview_clean.snapshot_digest,
            confirmed: true,
            idempotency_key: "clean-1".into(),
        },
    )
    .unwrap();
    assert_eq!(clean_report.status, SecurityReviewStatus::Completed);
    assert!(clean_report.findings.is_empty());
    assert!(clean_report.summary.contains("No concerns reported"));

    // Now add a file with diagnostic detail and eval.
    std::fs::write(
        f.project_path.join("risky.ts"),
        "export function run(x: string) { console.log(error.stack); return eval(x); }\n",
    )
    .unwrap();
    let preview_risky = preview_scope(&f.core, &f.project_id, &["risky.ts".into()]).unwrap();
    let risky_report = run_private_review(
        &f.core,
        &StartSecurityReviewRequest {
            project_id: f.project_id.clone(),
            selected_paths: vec!["risky.ts".into()],
            snapshot_digest: preview_risky.snapshot_digest,
            confirmed: true,
            idempotency_key: "risky-1".into(),
        },
    )
    .unwrap();
    assert_eq!(risky_report.status, SecurityReviewStatus::Completed);
    assert!(risky_report.findings.len() >= 2);
    assert!(
        risky_report
            .findings
            .iter()
            .any(|f| f.title.contains("Dynamic code evaluation"))
    );
    assert!(
        risky_report
            .findings
            .iter()
            .any(|f| f.title.contains("Excess diagnostic detail"))
    );
}

/// R4: Staleness detection when HEAD moves, plus disposition update.
#[test]
fn r4_detects_staleness_after_new_commit_and_updates_disposition() {
    let f = fixture();
    std::fs::write(
        f.project_path.join("diag.ts"),
        "export const dump = (err: Error) => err.stack;\n",
    )
    .unwrap();
    let preview = preview_scope(&f.core, &f.project_id, &["diag.ts".into()]).unwrap();
    let report = run_private_review(
        &f.core,
        &StartSecurityReviewRequest {
            project_id: f.project_id.clone(),
            selected_paths: vec!["diag.ts".into()],
            snapshot_digest: preview.snapshot_digest,
            confirmed: true,
            idempotency_key: "r4-1".into(),
        },
    )
    .unwrap();
    assert!(!report.stale);
    assert_eq!(report.findings.len(), 1);
    let finding_id = report.findings[0].id.clone();

    // Dismiss the finding locally.
    let dismissed = update_finding_disposition(
        &f.core,
        &f.project_id,
        &report.id,
        &finding_id,
        SecurityFindingDisposition::Dismissed,
    )
    .unwrap();
    assert_eq!(dismissed.disposition, SecurityFindingDisposition::Dismissed);

    // Advance HEAD to a newer commit -> report becomes stale while keeping original reviewed_head_sha.
    git_ok(&f.project_path, &["add", "diag.ts"]);
    git_ok(&f.project_path, &["commit", "-m", "add diag"]);
    let reloaded = get_report(&f.core, &f.project_id, &report.id).unwrap();
    assert!(reloaded.stale);
    assert_eq!(reloaded.reviewed_head_sha, report.reviewed_head_sha);
    assert_ne!(
        reloaded.current_head_sha.as_deref(),
        Some(reloaded.reviewed_head_sha.as_str())
    );
    assert_eq!(
        reloaded.findings[0].disposition,
        SecurityFindingDisposition::Dismissed
    );
}

/// R5: Cross-project isolation (discloses nothing) and deletion removes report & findings.
#[test]
fn r5_cross_project_isolation_and_deletion() {
    let f = fixture();
    std::fs::write(
        f.project_path.join("tls.rs"),
        "let _ = builder.danger_accept_invalid_certs(true);\n",
    )
    .unwrap();
    let preview = preview_scope(&f.core, &f.project_id, &["tls.rs".into()]).unwrap();
    let report = run_private_review(
        &f.core,
        &StartSecurityReviewRequest {
            project_id: f.project_id.clone(),
            selected_paths: vec!["tls.rs".into()],
            snapshot_digest: preview.snapshot_digest,
            confirmed: true,
            idempotency_key: "r5-1".into(),
        },
    )
    .unwrap();
    let finding_id = report.findings[0].id.clone();

    // Other project cannot list, read, update or delete this report (gets NotFound).
    assert!(
        list_reports(&f.core, &f.other_project_id)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        get_report(&f.core, &f.other_project_id, &report.id),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        update_finding_disposition(
            &f.core,
            &f.other_project_id,
            &report.id,
            &finding_id,
            SecurityFindingDisposition::Dismissed,
        ),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        delete_report(&f.core, &f.other_project_id, &report.id),
        Err(CoreError::NotFound(_))
    ));

    // Authorized deletion removes the report and cascades to findings.
    delete_report(&f.core, &f.project_id, &report.id).unwrap();
    assert!(matches!(
        get_report(&f.core, &f.project_id, &report.id),
        Err(CoreError::NotFound(_))
    ));
    let remaining_findings: i64 = f
        .core
        .store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM private_security_findings WHERE report_id = ?1",
            params![&report.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining_findings, 0);
}
