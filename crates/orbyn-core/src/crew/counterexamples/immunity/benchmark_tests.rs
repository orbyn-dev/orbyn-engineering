use async_trait::async_trait;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::watch;

use super::{ImmunityBenchmarkVerdict::*, StepOp::*, *};
use crate::crew::counterexamples::test_support::{plain_core, trusted_project, untrusted_project};
use crate::error::{CoreError, Result};
use crate::testing::TempDir;

const NODE_HARNESS: &str = r#"import { registerHooks } from "node:module"; let raw = ""; for await (const c of process.stdin) raw += c; const { target, tsSource, schedule } = JSON.parse(raw); const hooks = (() => { const s = []; let i = 0, fx = [], r = null, cur = null, q = false; const eq = (a, b) => a && b && a.length === b.length && a.every((v, k) => Object.is(v, b[k])); const run = () => { q = false; for (const [x, f] of fx.splice(0)) { x.c?.(); x.c = f() || null; } }; const draw = () => { i = 0; fx = []; cur = r(); if (fx.length && !q) { q = true; queueMicrotask(run); } return cur; }; const react = { useState(v) { const k = i++; if (!(k in s)) s[k] = typeof v === "function" ? v() : v; return [s[k], (n) => { const x = typeof n === "function" ? n(s[k]) : n; if (!Object.is(s[k], x)) { s[k] = x; draw(); } }]; }, useRef(v) { const k = i++; if (!(k in s)) s[k] = { current: v }; return s[k]; }, useCallback(f, d) { const k = i++; if (!s[k] || !eq(s[k].d, d)) s[k] = { f, d }; return s[k].f; }, useEffect(f, d) { const k = i++; if (!s[k] || !d || !eq(s[k].d, d)) { s[k] = s[k] || { c: null }; s[k].d = d; fx.push([s[k], f]); } } }; return { react, mount(f) { r = f; return draw(); }, cur: () => cur, unmount() { for (const x of s) x?.c?.(); } }; })(); let apiImpl = {}; const apiProxy = new Proxy({}, { get: (_, k) => (...a) => apiImpl[k](...a) }); registerHooks({ resolve(s, c, next) { return ["react", "../api", "../../../lib/useAsync", "../../../api/bridge"].includes(s) ? { url: "mock:///" + s.replace(/[^a-zA-Z0-9]/g, "_"), shortCircuit: true } : s === "target:///subject.ts" ? { url: s, shortCircuit: true } : next(s, c); }, load(u, c, next) { if (u === "target:///subject.ts") return { format: "module-typescript", source: tsSource, shortCircuit: true }; if (u === "mock:///react") { globalThis.__orbynReact = hooks.react; return { format: "module", source: "const r=globalThis.__orbynReact;export const {useCallback,useEffect,useRef,useState}=r;", shortCircuit: true }; } if (u.endsWith("_api")) { globalThis.__orbynApi = apiProxy; return { format: "module", source: "export const api=globalThis.__orbynApi;", shortCircuit: true }; } if (u.endsWith("useAsync")) return { format: "module", source: "export const toFailure=e=>e;", shortCircuit: true }; if (u.endsWith("bridge")) return { format: "module", source: "export const bridge=()=>undefined;", shortCircuit: true }; return next(u, c); } }); const mod = await import("target:///subject.ts"), flush = async () => { for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r)); }, defer = () => { let resolve; const promise = new Promise((r) => { resolve = r; }); return { promise, resolve }; }, pending = { initial: [], current: [] }, events = []; let active = "initial", transferred = false; if (target === "billing") { const conn = (org, t) => ({ provider: "openai", status: "connected", org_id: org, label: t, base_url: "u", connected_at: t }); let mode = "ok"; const q = []; apiImpl = { orgBilling: () => q.length ? q.shift() : Promise.resolve({ connections: [conn("org-1", "initial")], providers: [] }), orgBillingReconcile: () => mode === "ok" ? Promise.resolve({ provider: "openai", org_id: "org-1" }) : mode === "revoke" ? Promise.reject({ code: "not_connected", message: "revoked" }) : new Promise(() => {}) }; hooks.mount(() => mod.useOrgBilling()); await flush(); for (const s of schedule.steps) { let app = null, bad = false; if (s.kind === "startWork") { const d = defer(); q.push(d.promise); d.done = hooks.cur().load(); pending[s.owner].push(d); } else if (s.kind === "transferOwnership") { mode = "revoke"; await hooks.cur().reconcile("openai"); await flush(); mode = "hang"; active = s.owner; transferred = true; } else if (s.kind === "deliverCompletion") { const d = pending[s.owner].shift(); if (d) { d.resolve({ connections: [conn(s.owner === "initial" ? "org-1" : "org-2", s.owner)], providers: [] }); await d.done; await flush(); const st = hooks.cur().overview?.connections?.[0]; if (transferred && s.owner === "initial") { if (st?.status === "connected") { app = "initial"; bad = true; active = "initial"; } } else if (transferred && s.owner === "current") { if (st?.status === "connected" && st?.org_id === "org-2") app = "current"; } else if (st?.status === "connected") app = "initial"; } } events.push([active, app, bad]); } hooks.unmount(); } else { const timers = new Set(); let tid = 1; globalThis.setInterval = () => { const id = tid++; timers.add(id); return id; }; globalThis.clearInterval = (id) => { timers.delete(id); }; mod.resetPermissionsBridge(); const q = []; apiImpl = { computerPermissions: () => q.length ? q.shift() : Promise.resolve({ helper_installed: true, accessibility: false, screen_recording: false, microphone: false, platform: "macos" }) }; for (const s of schedule.steps) { let app = null, bad = false; if (s.kind === "startWork") { const d = defer(); q.push(d.promise); d.done = mod.readPermissionsGuideStatus().then((v) => ({ v }), (e) => ({ e })); pending[s.owner].push(d); } else if (s.kind === "transferOwnership") { await mod.startPermissionsPoll(); await flush(); active = s.owner; transferred = true; } else if (s.kind === "deliverCompletion") { const d = pending[s.owner].shift(); if (d) { const before = timers.size; const p = s.owner === "current" ? { helper_installed: true, accessibility: true, screen_recording: true, microphone: false, platform: "macos" } : { helper_installed: !transferred, accessibility: false, screen_recording: false, microphone: false, platform: "macos" }; d.resolve(p); const res = await d.done; await flush(); const after = timers.size; if (transferred && s.owner === "initial") { if (before > 0 && after === 0) { app = "initial"; bad = true; active = "initial"; } } else if (transferred && s.owner === "current") { if (res?.v?.helper_installed === true && res?.v?.accessibility === true && after > 0) app = "current"; } else if (!res?.e) app = "initial"; } } events.push([active, app, bad]); } mod.resetPermissionsBridge(); } process.stdout.write(JSON.stringify({ terminal: "completed", reportedViolation: false, events }));"#;

enum Eval {
    Git(&'static str, String),
    Simple(u8, AtomicBool),
} // 0=ok, 1=noisy, 2=flaky
#[async_trait]
impl ImmunityTargetEvaluator for Eval {
    async fn execute(
        &self,
        sched: &TransferSchedule,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<ExecutionTrace> {
        use ScheduleKind::*;
        if *cancel.borrow() {
            return Ok(err_trace());
        }
        match self {
            Eval::Simple(m, seen) => {
                let fail = *m == 2
                    && sched.kind == StaleCompletionAttack
                    && !seen.swap(true, Ordering::SeqCst);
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
            Eval::Git(target, ts_source) => {
                let mut child = Command::new("node")
                    .args(["--input-type=module", "-e", NODE_HARNESS])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true)
                    .spawn()
                    .map_err(|e| CoreError::Invalid(format!("node spawn: {e}")))?;
                let payload = serde_json::to_vec(&serde_json::json!({ "target": target, "tsSource": ts_source, "schedule": sched })).map_err(|e| CoreError::Invalid(e.to_string()))?;
                if let Some(mut s) = child.stdin.take()
                    && let Err(e) = s.write_all(&payload).await
                    && e.kind() != std::io::ErrorKind::BrokenPipe
                {
                    return Err(CoreError::Invalid(e.to_string()));
                }
                let out = tokio::select! {
                    _ = async { if cancel.wait_for(|v| *v).await.is_err() { std::future::pending::<()>().await; } } => return Ok(err_trace()),
                    res = child.wait_with_output() => res.map_err(|e| CoreError::Invalid(e.to_string()))?,
                };
                if !out.status.success() {
                    return Err(CoreError::Invalid(format!(
                        "node: {}",
                        String::from_utf8_lossy(&out.stderr)
                    )));
                }
                serde_json::from_slice(&out.stdout).map_err(|e| CoreError::Invalid(e.to_string()))
            }
        }
    }
}

fn load_git_rev(target: &str, rev: &str) -> Option<String> {
    let path = if target == "billing" {
        "web/src/features/usage/orgBilling/useOrgBilling.ts"
    } else {
        "web/src/features/plugins/state/permissionsBridge.ts"
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.parent()?;
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["show", &format!("{rev}:{path}")])
        .output()
        .unwrap();
    if out.status.success() {
        return Some(String::from_utf8(out.stdout).unwrap());
    }
    let sh = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--is-shallow-repository"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&sh.stdout).trim(),
        "true",
        "git show {rev}:{path}"
    );
    None
}

fn cap(id: &str) -> ComponentCapability {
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
async fn historical_voice_rule_transfers_to_billing_and_permissions_revisions() {
    let specs = [
        ("billing", "d378272dd3~1", true),
        ("billing", "d378272dd3", false),
        ("permissions", "abcfa5eac3~1", true),
        ("permissions", "abcfa5eac3", false),
    ];
    let Some(sources) = specs
        .iter()
        .map(|(t, r, f)| load_git_rev(t, r).map(|src| (*t, *r, *f, src)))
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let (dir, mut rule, (_tx, cancel)) = (TempDir::new(), voice_rule(), watch::channel(false));
    let core = plain_core(&dir);
    let (pid, _) = trusted_project(&core, &dir, "immunity");
    for (target, rev, expect_fail, ts_source) in sources {
        let rep = core
            .run_bug_immunity_transfer(
                &pid,
                &mut rule,
                &cap(target),
                &Eval::Git(target, ts_source),
                cancel.clone(),
            )
            .await
            .expect(rev);
        assert!(
            rep.rule_id == "voice-handoff-1"
                && rep.source_revision == "09b225ae81"
                && rep.positive_control_passed
                && rep.negative_control_passed
                && rep.false_positives == 0
                && !rep.cancelled,
            "{rev}: {rep:?}"
        );
        if expect_fail {
            let steps = rep.minimized_steps.as_ref().unwrap();
            assert!(
                rep.verdict == FailureReproducedTwice
                    && rep.attack_reproduced_twice
                    && steps.iter().map(|s| s.kind).eq([
                        StartWork,
                        TransferOwnership,
                        DeliverCompletion
                    ])
            );
        } else {
            assert!(
                rep.verdict == FixVerifiedWithControls
                    && !rep.attack_reproduced_twice
                    && rep.minimized_steps.is_none()
            );
        }
    }
}

async fn run_s(
    core: &crate::app::Core,
    p: &str,
    r: &mut ImmunityRule,
    m: u8,
    rx: watch::Receiver<bool>,
) -> Result<ImmunityRunReport> {
    let (c, e) = (cap("mock"), Eval::Simple(m, AtomicBool::new(false)));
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
