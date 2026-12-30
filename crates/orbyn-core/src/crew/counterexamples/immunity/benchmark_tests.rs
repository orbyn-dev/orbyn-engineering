use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    ImmunityComponentCapability, ImmunityEvaluationRequest, ImmunityStepOp, ImmunityVerdict,
};
use tokio::sync::watch;

use super::{ImmunityBenchmarkVerdict::*, *};
use crate::crew::counterexamples::test_support::{plain_core, trusted_project, untrusted_project};
use crate::crew::fixtures;
use crate::error::{CoreError, Result};
use crate::source_control::git::git_hardened_output_capped;
use crate::testing::TempDir;

#[derive(Debug, PartialEq, Eq)]
enum BenchmarkFixtureError {
    FixtureUnavailable {
        rev: String,
        path: String,
        shallow: bool,
        detail: String,
    },
}

const HISTORICAL_FIXTURE_SPECS: &[(&str, &str)] = &[
    (
        "09b225ae81",
        "crates/orbyn-core/src/plugins/voice/live/session.rs",
    ),
    (
        "d378272dd3~1",
        "web/src/features/usage/orgBilling/useOrgBilling.ts",
    ),
    (
        "d378272dd3",
        "web/src/features/usage/orgBilling/useOrgBilling.ts",
    ),
    (
        "abcfa5eac3~1",
        "web/src/features/plugins/state/permissionsBridge.ts",
    ),
    (
        "abcfa5eac3",
        "web/src/features/plugins/state/permissionsBridge.ts",
    ),
    (
        "07cc5d36f0~1",
        "web/src/features/panels/diff/openChanged.ts",
    ),
    ("07cc5d36f0", "web/src/features/panels/diff/openChanged.ts"),
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate manifest has repo root grandparent")
        .to_path_buf()
}

async fn verify_historical_fixtures(root: &Path) -> std::result::Result<(), BenchmarkFixtureError> {
    let shallow = matches!(
        git_hardened_output_capped(root, &["rev-parse", "--is-shallow-repository"], 256).await,
        Ok((status, out)) if status.success() && String::from_utf8_lossy(&out).trim() == "true"
    );
    for &(rev, path) in HISTORICAL_FIXTURE_SPECS {
        let spec = format!("{rev}:{path}");
        match git_hardened_output_capped(root, &["cat-file", "-e", &spec], 256).await {
            Ok((status, _)) if status.success() => {}
            Ok((status, _)) => {
                return Err(BenchmarkFixtureError::FixtureUnavailable {
                    rev: (*rev).to_owned(),
                    path: (*path).to_owned(),
                    shallow,
                    detail: format!(
                        "FixtureUnavailable: historical fixture '{spec}' is missing (exit={status}, shallow={shallow})"
                    ),
                });
            }
            Err(error) => {
                return Err(BenchmarkFixtureError::FixtureUnavailable {
                    rev: (*rev).to_owned(),
                    path: (*path).to_owned(),
                    shallow,
                    detail: format!(
                        "FixtureUnavailable: failed checking '{spec}' (shallow={shallow}): {error}"
                    ),
                });
            }
        }
    }
    Ok(())
}

fn wire_cap(id: &str) -> ImmunityComponentCapability {
    ImmunityComponentCapability {
        component_id: id.into(),
        owner_token_kind: "session_gen".into(),
        start_op: "start".into(),
        transfer_op: "transfer".into(),
        complete_op: "complete".into(),
        state_probe_op: "probe".into(),
    }
}

fn engine_cap(id: &str) -> ComponentCapability {
    ComponentCapability {
        component_id: id.into(),
        owner_token_kind: "session_gen".into(),
        start_op: "start".into(),
        transfer_op: "transfer".into(),
        complete_op: "complete".into(),
        state_probe_op: "probe".into(),
    }
}

fn voice_rule() -> ImmunityRule {
    ImmunityRule::extract(
        "voice-handoff-1",
        "Stale guard",
        "voice",
        "09b225ae81",
        RulePattern::OwnershipHandoff,
    )
    .unwrap()
}

#[tokio::test]
#[ignore = "requires full git history containing 09b225ae81, d378272dd3, abcfa5eac3, 07cc5d36f0 (#6075)"]
async fn historical_voice_rule_transfers_via_default_prod_evaluator_across_three_components() {
    let root = repo_root();
    verify_historical_fixtures(&root)
        .await
        .unwrap_or_else(|err| panic!("Historical Bug Immunity fixtures must be present: {err:?}"));

    let dir = TempDir::new();
    let core = plain_core(&dir);
    // Register the real repository checkout as a trusted project. Never call set_immunity_evaluator_for_test.
    let project = fixtures::project(&core, &root.to_string_lossy(), "repo-immunity", true);
    core.store.trust_project(&project.id, "test").unwrap();
    core.crew_immunity_propose_rule(&project.id, voice_rule())
        .unwrap();

    let specs = [
        ("billing", Some("d378272dd3~1"), true),
        ("billing", Some("d378272dd3"), false),
        ("permissions", Some("abcfa5eac3~1"), true),
        ("permissions", Some("abcfa5eac3"), false),
        // 3rd previously unseen real component: diff file-handoff guard (`07cc5d36f0~1` vs `07cc5d36f0` & live HEAD).
        ("diff_open_changed", Some("07cc5d36f0~1"), true),
        ("diff_open_changed", Some("07cc5d36f0"), false),
        ("diff_open_changed", None, false),
    ];

    for (target, rev, expect_fail) in specs {
        let rep = core
            .crew_immunity_evaluate(
                &project.id,
                ImmunityEvaluationRequest {
                    rule_id: "voice-handoff-1".into(),
                    target: wire_cap(target),
                    target_revision: rev.map(str::to_owned),
                    run_id: None,
                    provisional: Some(true),
                },
            )
            .await
            .unwrap_or_else(|err| panic!("{target} @ {rev:?}: {err}"));

        assert!(
            rep.rule_id == "voice-handoff-1"
                && rep.source_revision == "09b225ae81"
                && rep.positive_control_passed
                && rep.negative_control_passed
                && rep.false_positives == 0
                && !rep.cancelled,
            "{target} @ {rev:?}: {rep:?}"
        );
        if expect_fail {
            let steps = rep.minimized_steps.as_ref().unwrap();
            assert_eq!(rep.verdict, ImmunityVerdict::FailureReproducedTwice);
            assert!(rep.attack_reproduced_twice);
            assert!(steps.iter().map(|s| s.kind).eq([
                ImmunityStepOp::StartWork,
                ImmunityStepOp::TransferOwnership,
                ImmunityStepOp::DeliverCompletion,
            ]));
        } else {
            assert_eq!(rep.verdict, ImmunityVerdict::FixVerifiedWithControls);
            assert!(!rep.attack_reproduced_twice);
            assert!(rep.minimized_steps.is_none());
        }
    }
}

#[tokio::test]
async fn default_prod_evaluator_verifies_live_head_components_without_test_hook() {
    let root = repo_root();
    let dir = TempDir::new();
    let core = plain_core(&dir);
    let project = fixtures::project(&core, &root.to_string_lossy(), "repo-live-head", true);
    core.store.trust_project(&project.id, "test").unwrap();
    core.crew_immunity_propose_rule(&project.id, voice_rule())
        .unwrap();

    for target in ["billing", "permissions", "diff_open_changed"] {
        let rep = core
            .crew_immunity_evaluate(
                &project.id,
                ImmunityEvaluationRequest {
                    rule_id: "voice-handoff-1".into(),
                    target: wire_cap(target),
                    target_revision: None,
                    run_id: None,
                    provisional: Some(true),
                },
            )
            .await
            .unwrap_or_else(|err| panic!("{target} @ HEAD: {err}"));
        assert_eq!(rep.verdict, ImmunityVerdict::FixVerifiedWithControls);
        assert!(rep.positive_control_passed);
        assert!(rep.negative_control_passed);
        assert_eq!(rep.false_positives, 0);
        assert!(!rep.attack_reproduced_twice);
        assert!(!rep.cancelled);
    }
}

#[tokio::test]
async fn default_prod_evaluator_fails_explicitly_on_missing_revision_component_and_runtime() {
    let root = repo_root();
    let dir = TempDir::new();
    let core = plain_core(&dir);
    let project = fixtures::project(&core, &root.to_string_lossy(), "repo-failures", true);
    core.store.trust_project(&project.id, "test").unwrap();
    core.crew_immunity_propose_rule(&project.id, voice_rule())
        .unwrap();

    // Missing Git revision refuses explicitly (never silently passes).
    assert!(matches!(
        core.crew_immunity_evaluate(
            &project.id,
            ImmunityEvaluationRequest {
                rule_id: "voice-handoff-1".into(),
                target: wire_cap("diff_open_changed"),
                target_revision: Some("0000000000deadbeef".into()),
                run_id: None,
                provisional: Some(true),
            },
        )
        .await,
        Err(CoreError::NotFound(_))
    ));

    // Invalid target revision tokens refuse explicitly with CoreError::Invalid (HTTP 400).
    for bad_rev in ["../escape", "^HEAD", "~1", "."] {
        assert!(
            matches!(
                core.crew_immunity_evaluate(
                    &project.id,
                    ImmunityEvaluationRequest {
                        rule_id: "voice-handoff-1".into(),
                        target: wire_cap("diff_open_changed"),
                        target_revision: Some(bad_rev.into()),
                        run_id: None,
                        provisional: Some(true),
                    },
                )
                .await,
                Err(CoreError::Invalid(_))
            ),
            "expected Invalid for '{bad_rev}'"
        );
    }

    // Unknown component fails explicitly.
    assert!(matches!(
        core.crew_immunity_evaluate(
            &project.id,
            ImmunityEvaluationRequest {
                rule_id: "voice-handoff-1".into(),
                target: wire_cap("unknown_component"),
                target_revision: None,
                run_id: None,
                provisional: Some(true),
            },
        )
        .await,
        Err(CoreError::Invalid(_))
    ));

    // Unavailable Node.js runtime fails explicitly with structured unavailable refusal.
    let missing_node = ProcessImmunityTargetEvaluator::with_config(
        "orbyn-test-missing-node-binary",
        Duration::from_secs(5),
    );
    let (_tx, rx) = watch::channel(false);
    let err = core
        .crew_immunity_evaluate_with(
            &project.id,
            ImmunityEvaluationRequest {
                rule_id: "voice-handoff-1".into(),
                target: wire_cap("diff_open_changed"),
                target_revision: None,
                run_id: None,
                provisional: Some(true),
            },
            &missing_node,
            rx,
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        CoreError::Refused {
            status: 503,
            code: "immunity_runtime_unavailable",
            ..
        }
    ));
}

#[tokio::test]
async fn missing_or_shallow_repo_fixtures_report_fixture_unavailable_instead_of_silent_pass() {
    let dir = TempDir::new();
    let empty_repo = dir.path().join("shallow-repo");
    std::fs::create_dir_all(&empty_repo).unwrap();
    let (status, _) = git_hardened_output_capped(&empty_repo, &["init", "-q"], 1024)
        .await
        .unwrap();
    assert!(status.success());

    let err = verify_historical_fixtures(&empty_repo).await.unwrap_err();
    assert!(matches!(
        err,
        BenchmarkFixtureError::FixtureUnavailable { ref rev, ref path, .. }
        if rev == "09b225ae81" && path.contains("voice/live/session.rs")
    ));
}

enum SimpleEval {
    Mode(u8, AtomicBool), // 0=ok, 1=noisy, 2=flaky
}

#[async_trait]
impl ImmunityTargetEvaluator for SimpleEval {
    async fn execute(
        &self,
        sched: &TransferSchedule,
        cancel: watch::Receiver<bool>,
    ) -> Result<ExecutionTrace> {
        use ScheduleKind::*;
        if *cancel.borrow() {
            return Ok(err_trace());
        }
        let Self::Mode(m, seen) = self;
        let fail =
            *m == 2 && sched.kind == StaleCompletionAttack && !seen.swap(true, Ordering::SeqCst);
        let owner = if sched.kind == NegativeControl || fail {
            OwnerSlot::Initial
        } else {
            OwnerSlot::Current
        };
        Ok(ExecutionTrace {
            terminal: Terminal::Completed,
            reported_violation: *m == 1 && sched.kind == PositiveControl,
            events: vec![(owner, Some(owner), fail)],
        })
    }
}

async fn run_s(
    core: &crate::app::Core,
    p: &str,
    r: &mut ImmunityRule,
    m: u8,
    rx: watch::Receiver<bool>,
) -> Result<ImmunityRunReport> {
    let (c, e) = (
        engine_cap("mock"),
        SimpleEval::Mode(m, AtomicBool::new(false)),
    );
    core.run_bug_immunity_transfer(p, r, &c, &e, rx).await
}

#[tokio::test]
async fn immunity_runtime_enforces_cancellation_false_positives_and_trust() {
    let (dir, mut rule) = (TempDir::new(), voice_rule());
    let core = plain_core(&dir);
    let ((tr, _), (un, _)) = (
        trusted_project(&core, &dir, "tr"),
        untrusted_project(&core, &dir, "un"),
    );
    let (tx, rx0) = watch::channel(false);
    let rx = || watch::channel(false).1;
    tx.send(true).unwrap();
    let r1 = run_s(&core, &tr, &mut rule, 0, rx0).await.unwrap();
    assert!(r1.cancelled && r1.verdict == Cancelled);
    let r2 = run_s(&core, &tr, &mut rule, 1, rx()).await.unwrap();
    assert!(
        r2.verdict == FalseAlarmDetected
            && r2.false_positives > 0
            && rule.effectiveness.needs_review()
    );
    assert!(matches!(
        run_s(&core, &un, &mut rule, 0, rx()).await,
        Err(CoreError::FolderUntrusted)
    ));
    let mut flaky = voice_rule();
    let r3 = run_s(&core, &tr, &mut flaky, 2, rx()).await.unwrap();
    assert!(
        r3.verdict == Inconclusive
            && !r3.attack_reproduced_twice
            && flaky.effectiveness.true_positives == 0
    );
}
