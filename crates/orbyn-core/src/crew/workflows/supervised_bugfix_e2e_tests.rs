//! End-to-end verification of the supervised bug-fix workflow (#4445 / B07).
//!
//! Wires B01–B06 (`#4439`–`#4444`) and isolated worker workspaces (`#4436`) on a real
//! persisted `Core` + SQLite `Store` + isolated local Git repo with bare `origin`
//! (zero network calls, zero live credentials).

use std::path::{Path, PathBuf};
use std::process::Command;

use orbyn_contracts::{
    ActionKind, AutopilotHeldState, CrewBotConfig, CrewGoal, CrewGoalPlan, CrewId, CrewMember,
    CrewTimestamp, CrewToken, CrewWorkflow, CrewWorkflowBinding, ModelSelection, NeedsYouKind,
    ProjectCrewProfile, ProjectCrewProfileState, SessionWorkspaceMode, UpsertTask,
};
use orbyn_crew::autopilot::hard::Scene;
use orbyn_crew::goal::policy::{
    RoleToolPolicy, StepPolicyContext, StepPolicyDecision, StepRiskTier, ToolPolicyDecision,
    evaluate_role_tool_action, evaluate_step_policy, verify_independent_review,
};
use orbyn_crew::goal::repair_attempts;
use serde_json::{Value, json};

use crate::app::{Core, CoreConfig};
use crate::conversation::automations::{
    TriggerSourceKind, WorkflowAdmissionOutcome, WorkflowAdmissionRequest,
};
use crate::crew::Stamper;
use crate::crew::capacity::{
    CapacityDecision, CapacityReservationRequest, CapacitySettlement, OperatingWindowBudget,
};
use crate::crew::fixtures::{self, ThreadSeed, git};
use crate::crew::goal::CrewGoalStore;
use crate::crew::workflows::change_proposals::{
    ProposalSourceOrigin, parse_conversational_workflow_request,
};
use crate::crew::workspaces::{
    AcquireWorkspaceLease, WorkerWorkspaceLease, WorkspaceCapability, WorkspaceLeaseError,
    WorkspaceLeaseState,
};
use crate::error::CoreError;
use crate::governance::approvals::ActionAsk;
use crate::store::{ForgeMerge, ForgePhase, crew_workflow_revision};
use crate::testing::TempDir;
use crate::util::{format_unix, unix_now};

const NOW_MS: i64 = 1_700_010_000_000;
const EXPIRES_MS: i64 = NOW_MS + 6 * 3_600_000;
const CHECK_CMD: &str = "sh tests/check.sh";

fn open_core(data: &Path) -> Core {
    let mut cfg = CoreConfig::new(data.to_path_buf(), "http://127.0.0.1:1".into());
    (
        cfg.crew_preview,
        cfg.crew_confine_workers,
        cfg.engines.lookup_latest,
    ) = (true, false, false);
    Core::open(cfg).expect("open Core")
}

fn rev(repo: &Path, spec: &str) -> String {
    git(repo, &["rev-parse", spec])
}

fn init_git_fixture(dir: &TempDir) -> (PathBuf, PathBuf, String) {
    let (origin, repo) = (dir.path().join("origin.git"), dir.path().join("repo"));
    git(&origin, &["init", "--bare", "-b", "main"]);
    git(&repo, &["init", "-b", "main"]);
    let orig_s = origin.to_string_lossy().into_owned();
    git(&repo, &["remote", "add", "origin", &orig_s]);
    for d in ["src", "tests"] {
        std::fs::create_dir_all(repo.join(d)).expect(d);
    }
    std::fs::write(repo.join("src/calc.sh"), "#!/bin/sh\necho 3\n").expect("calc");
    let chk = "#!/bin/sh\n[ \"$(sh src/calc.sh)\" = \"4\" ]\n";
    std::fs::write(repo.join("tests/check.sh"), chk).expect("check");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "chore: seed buggy calc fixture"]);
    git(&repo, &["push", "-u", "origin", "main"]);
    let head = rev(&repo, "HEAD");
    (origin, repo, head)
}

fn run_check(co: &Path) -> bool {
    let mut cmd = Command::new("sh");
    cmd.arg("tests/check.sh").current_dir(co);
    cmd.status().expect("sh").success()
}

fn scene<'a>(wt: &'a Path, data: &'a Path, branch: &'a str) -> Scene<'a> {
    Scene {
        worktree: wt,
        protected: &[],
        allowed_hosts: &[],
        data_dir: Some(data),
        branch: Some(branch),
        default_branch: Some("main"),
    }
}

fn seed_project(c: &Core, repo: &Path) -> (String, Vec<CrewBotConfig>) {
    let proj = fixtures::project(c, &repo.to_string_lossy(), "bugfix-fixture", true);
    c.store.trust_project(&proj.id, "test").expect("trust");
    let roster: Vec<CrewBotConfig> = serde_json::from_str(
        r#"[{"id":"builder-1","name":"builder-1","role":"builder","provider":"claude","model":"claude-sonnet-4","enabled":true},{"id":"tester-1","name":"tester-1","role":"tester","provider":"claude","model":"claude-sonnet-4","enabled":true},{"id":"reviewer-1","name":"reviewer-1","role":"reviewer","provider":"openai","model":"gpt-5.4","enabled":true}]"#,
    ).expect("roster");
    let mut prof = ProjectCrewProfile::unconfigured(&proj.id);
    prof.state = ProjectCrewProfileState::Ready;
    prof.checks = vec![CHECK_CMD.into()];
    prof.roster = roster.clone();
    c.store.save_project_crew_profile(&prof, "test").expect("p");
    (proj.id, roster)
}

fn save_workflow_and_task(c: &Core, pid: &str) -> (CrewWorkflow, CrewWorkflowBinding, String) {
    let mut wf: CrewWorkflow = serde_json::from_str(
        r#"{"id":"wf-bugfix-v1","project_id":"","name":"Supervised Bugfix","version":1,"revision":"","created_at":"2026-12-21T00:00:00Z","updated_at":"2026-12-21T00:00:00Z","steps":[{"id":"fix","label":"fix","kind":"work","role":"builder","depends_on":[]},{"id":"check","label":"check","kind":"check","role":"tester","depends_on":["fix"],"check":{"kind":"project","commands":["sh tests/check.sh"]}},{"id":"review","label":"review","kind":"review","role":"reviewer","depends_on":["fix","check"],"review":true,"review_kind":"independent"},{"id":"deliver","label":"deliver","kind":"delivery","role":"lead","depends_on":["fix","check","review"]}]}"#,
    ).expect("wf");
    wf.project_id = pid.into();
    wf.revision = crew_workflow_revision(&wf.name, &wf.steps);
    c.store.insert_crew_workflow(&wf).expect("insert wf");
    let binding = CrewWorkflowBinding {
        workflow_id: wf.id.clone(),
        workflow_version: wf.version,
        workflow_revision: wf.revision.clone(),
        objective_template: Some("Fix ticket #42 off-by-one in src/calc.sh".into()),
    };
    let preview = c.crew_workflow_dry_run(pid, &binding).expect("dry-run");
    assert!(preview.valid && preview.step_count == 4);
    assert!(c.store.tasks().expect("tasks").is_empty());
    let mut up: UpsertTask = serde_json::from_str(
        r#"{"project_id":"","name":"Ticket Bugfix","prompt":"Repair tickets","engine":"claude","schedule":{"kind":"interval","every_minutes":60}}"#,
    ).expect("upsert");
    up.project_id = pid.into();
    up.crew_workflow = Some(binding.clone());
    (wf, binding, c.save_task(up, "user").expect("save task").id)
}

struct GoalCtx<'a> {
    c: &'a Core,
    dir: &'a TempDir,
    repo: &'a Path,
    pid: &'a str,
    lead: &'a str,
    goal: &'a str,
    roster: &'a [CrewBotConfig],
}

impl GoalCtx<'_> {
    fn lease_req(&self, task: &str, n: u32, co: &Path) -> AcquireWorkspaceLease {
        AcquireWorkspaceLease {
            workspace_id: None,
            project_id: self.pid.into(),
            goal_id: self.goal.into(),
            task_id: task.into(),
            attempt_number: n,
            worker_id: "builder-1".into(),
            mode: SessionWorkspaceMode::Code,
            parent_cwd: Some(self.repo.to_path_buf()),
            checkout: Some(co.to_path_buf()),
            preview_tab_id: None,
            expires_at: format_unix(unix_now() + 3600),
            policy_revision: "rev-2".into(),
        }
    }

    fn claim_start(&self, step: &str, task: &str, bot: &CrewBotConfig) {
        let s = &self.c.store;
        s.claim_crew_goal_bot(self.lead, self.goal, step, task, bot, step)
            .expect("claim");
        let sel = ModelSelection {
            model: Some(bot.model.clone()),
            ..Default::default()
        };
        s.start_crew_goal_bot(self.lead, task, Some(step), &bot.provider, &sel)
            .expect("start");
    }

    fn mark(&self, task: &str, state: &str, ev: &str) {
        let s = &self.c.store;
        s.mark_crew_goal_attempt(self.lead, task, state, Some(ev))
            .expect("mark");
    }

    fn goal(&self) -> CrewGoal {
        let s = &self.c.store;
        s.crew_goal(self.lead).expect("goal").expect("exists")
    }

    fn step_dec(&self, step: &str, b: &CrewBotConfig, p: &RoleToolPolicy) -> StepPolicyDecision {
        let g = self.goal();
        evaluate_step_policy(&StepPolicyContext {
            goal: &g,
            step_id: step,
            risk_tier: StepRiskTier::High,
            bot: b,
            available_bots: self.roster,
            role_policy: p,
        })
    }

    fn fix_attempt(&self, n: u32, br: &str, out: &str) -> (PathBuf, WorkerWorkspaceLease, String) {
        let wt = self.dir.path().join(format!("wt-a{n}"));
        let wt_s = wt.to_string_lossy().into_owned();
        git(self.repo, &["worktree", "add", "-b", br, &wt_s]);
        let task = format!("fix-a{n}");
        let ls = &self.c.crew.workspace_leases;
        let l = ls.acquire(self.lease_req(&task, n, &wt)).expect("lease");
        assert_eq!(l.state, WorkspaceLeaseState::Active);
        let cap = WorkspaceCapability::Act;
        ls.authorize_dispatch(&l.workspace_id, self.pid, l.generation, cap, unix_now())
            .expect("a");
        self.claim_start("fix", &task, &self.roster[0]);
        std::fs::write(wt.join("src/calc.sh"), format!("#!/bin/sh\necho {out}\n")).expect("calc");
        git(&wt, &["add", "src/calc.sh"]);
        git(&wt, &["commit", "-m", &format!("fix: attempt {n}")]);
        let head = rev(&wt, "HEAD");
        let s = &self.c.store;
        s.finish_crew_goal_writer(self.lead, &task, &head, &format!("A{n}"))
            .expect("fw");
        (wt, l, head)
    }

    fn complete_with_delivery(&self, head: &str) {
        let s = &self.c.store;
        let (l, g) = (self.lead, self.goal);
        s.claim_crew_goal_step(l, g, "deliver", "deliver-a1", "lead-01", "Lead", "PR")
            .expect("d");
        self.mark("deliver-a1", "running", "Opening draft PR #42");
        let ev = format!("Verified HEAD {head}\nDraft PR #42");
        self.mark("deliver-a1", "succeeded", &ev);
        let done = s
            .control_crew_goal(l, g, "complete", Some("Draft PR #42."))
            .expect("done");
        assert_eq!(done.state, "completed");
    }
}

fn is_step_deny(d: StepPolicyDecision, want: &str) -> bool {
    matches!(d, StepPolicyDecision::Deny { code, .. } if code == want)
}

fn is_role_deny(d: ToolPolicyDecision, want: Option<&str>) -> bool {
    matches!(d, ToolPolicyDecision::DenyRole { code, .. } if want.is_none_or(|w| w == code))
}

fn seed_live_task(c: &Core, lead: &str, co: &Path) -> (String, String) {
    let s = Stamper {
        crew_id: CrewId::new("crew-bugfix").expect("crew"),
        engine: CrewToken::new("claude").expect("engine"),
        member: CrewMember::new("lead-01").expect("member"),
        now: CrewTimestamp::new("2026-12-21T00:05:00Z").expect("ts"),
    };
    let bv: Value = serde_json::from_str(
        r#"{"kind":"implement","outcome":"Fix calc.sh off-by-one bug for ticket #42.","inputs":[],"files":[{"path":"src/**","mode":"write"}],"allowed_effects":["read_repo","write_leased","run_checks"],"stop_when":["sh tests/check.sh exits 0"],"budget":{"turns":20,"minutes":30}}"#,
    ).expect("b");
    let kv: Value = serde_json::from_str(
        r#"{"checks":[{"id":"chk","kind":"command","params":{"run":"sh tests/check.sh"},"proves":"4"}],"protected_paths":["tests/**"]}"#,
    ).expect("k");
    let brief = s.brief(&bv).expect("brief");
    let key = s.answer_key(&kv, &brief.id).expect("key");
    let st = &c.store;
    let task = st
        .create_crew_task(&brief, &key, "run-bugfix-42")
        .expect("task");
    st.add_crew_run(&task.id, lead, "builder-1").expect("run");
    let w = format!("worker-{}", task.id);
    st.set_crew_worker(&task.id, &w, &co.to_string_lossy(), None)
        .expect("worker");
    (task.id, w)
}

fn hold_cmd(c: &Core, tid: &str, worker: &str, cmd: &str) -> String {
    let task = c.store.crew_task(tid).expect("read").expect("task");
    let ask = ActionAsk {
        kind: ActionKind::Command,
        target: cmd.into(),
        summary: format!("Run: {cmd}"),
        detail: json!({ "command": cmd }),
        paths: Vec::new(),
    };
    let why = "Needs human approval.";
    c.held_make(&task, worker, &ask, why, &[], unix_now())
        .expect("hold")
}

async fn assert_hold_locked(c: &Core, hold_id: &str, now: i64) {
    let items = c.crew_needs_you().expect("ny").items;
    let k = NeedsYouKind::CommandApproval;
    let item = items
        .iter()
        .find(|i| i.kind == k && i.id == hold_id)
        .expect("hold item");
    assert!(item.version.is_some());
    let dis = c.crew_needs_you_dismiss_versioned(
        k,
        hold_id,
        Some(&item.since),
        item.version.as_deref(),
        "user",
    );
    assert!(matches!(dis, Err(CoreError::Invalid(_))));
    let app = c.autopilot_approve_once_at(hold_id, None, now).await;
    assert!(matches!(app, Err(CoreError::PresenceRequired)));
}

#[tokio::test]
async fn supervised_bugfix_e2e_from_ticket_through_repair_review_and_approved_draft_pr() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let (origin, repo, base_head) = init_git_fixture(&dir);
    assert!(!run_check(&repo), "fixture must fail before repair");

    // 1. Versioned workflow + dry-run (#4440) and restart-safe admission (#4442).
    let c = open_core(&data);
    let (pid, roster) = seed_project(&c, &repo);
    let (wf, binding, tid) = save_workflow_and_task(&c, &pid);
    let req = WorkflowAdmissionRequest {
        project_id: pid.clone(),
        task_id: tid,
        source_kind: TriggerSourceKind::Issue,
        occurrence_key: "ticket-bug-42".into(),
        workflow_binding: Some(binding.clone()),
        trust_verified: true,
        prerequisite_met: true,
        now_ms: NOW_MS,
    };
    let WorkflowAdmissionOutcome::Admitted { dedupe_key } =
        c.admit_workflow_trigger(&req).expect("admit")
    else {
        panic!("expected Admitted");
    };
    let dup = WorkflowAdmissionOutcome::DuplicateSkipped { dedupe_key };
    assert_eq!(c.admit_workflow_trigger(&req).expect("dup"), dup);
    drop(c);
    let c = open_core(&data);
    let mut replay = req;
    replay.now_ms = NOW_MS + 30_000;
    assert_eq!(c.admit_workflow_trigger(&replay).expect("replay"), dup);

    // 2. Operating-window capacity + conversational change preview/confirm (#4443 + #4444).
    let budget: OperatingWindowBudget = serde_json::from_str(
        r#"{"window_id":"win-42","window_start_utc_ms":0,"window_end_utc_ms":9000000000000,"timezone":"UTC","max_concurrent_workers":1,"max_active_computers":1,"max_input_tokens":1000000,"max_output_tokens":250000,"max_cost_micros":2000000}"#,
    ).expect("budget");
    c.crew_configure_window_capacity(&pid, budget);
    let chat = "Let 2 builders work tonight until 06:00 UTC with $5 cap";
    let preq = parse_conversational_workflow_request(
        chat,
        ProposalSourceOrigin::HumanChat,
        "UTC",
        EXPIRES_MS,
        vec!["run-bugfix-42".into()],
    )
    .expect("parse");
    let prop = c
        .create_workflow_change_proposal(&pid, preq, NOW_MS)
        .expect("preview");
    let before = c.crew_workflow_change_config_snapshot(&pid, NOW_MS);
    assert_eq!(before.revision, 1);
    assert_eq!(before.effective_budget.max_concurrent_workers, 1);
    let rcpt = c
        .apply_workflow_change_proposal(&pid, &prop.proposal_id, 1, true, NOW_MS + 1_000)
        .expect("ok");
    assert_eq!(rcpt.applied_revision, 2);
    let after = c.crew_workflow_change_config_snapshot(&pid, NOW_MS + 1_000);
    assert_eq!(after.effective_budget.max_concurrent_workers, 2);
    assert_eq!(after.effective_budget.max_cost_micros, Some(5_000_000));
    let cap_req: CapacityReservationRequest = serde_json::from_str(
        r#"{"worker_id":"builder-1","workers":1,"computers":1,"estimated_input_tokens":4000,"estimated_output_tokens":1500,"estimated_cost_micros":400000,"spend_sensitive":true}"#,
    ).expect("cap req");
    let CapacityDecision::Admitted(res) =
        c.crew_reserve_window_capacity(&pid, cap_req, NOW_MS + 2_000)
    else {
        panic!("expected capacity Admitted");
    };

    // 3. Bounded repair + read-only Tester + independent Reviewer (#4441 + #4436).
    let (store, leases) = (&c.store, &c.crew.workspace_leases);
    let repo_s = repo.to_string_lossy().into_owned();
    let lead = fixtures::thread(&c, ThreadSeed::new(&pid, "Ticket #42", "claude", &repo_s));
    let base: CrewGoalPlan = serde_json::from_str(
        r#"{"objective":"Fix ticket #42 off-by-one in src/calc.sh","acceptance":"sh tests/check.sh exits 0 and independent review passes","delivery":"pr","steps":[]}"#,
    ).expect("base");
    let obj = binding.objective_template.as_deref();
    let plan = super::plan_from_workflow(&wf, &base, obj).expect("plan");
    let dest = Some("https://example.invalid/org/repo#main".into());
    let goal = store.create_crew_goal(&lead.id, plan, dest).expect("goal");
    let ctx = GoalCtx {
        c: &c,
        dir: &dir,
        repo: &repo,
        pid: &pid,
        lead: &lead.id,
        goal: &goal.id,
        roster: &roster,
    };
    let shared = leases.acquire(ctx.lease_req("bad", 1, &repo));
    assert!(matches!(
        shared,
        Err(WorkspaceLeaseError::SharedCheckoutForbidden)
    ));

    // Attempt 1: isolated worktree, still buggy -> Tester fails & preserves evidence.
    let (builder, tester, reviewer) = (&roster[0], &roster[1], &roster[2]);
    let (wt1, l1, _) = ctx.fix_attempt(1, "feat/ticket-42-a1", "5");
    let tpol = RoleToolPolicy::read_only_tester(vec![CHECK_CMD.into()]);
    let sc = scene(&wt1, &data, "feat/ticket-42-a1");
    let wp = ["src/calc.sh".into()];
    let eval = |st, p, k, t, ps| evaluate_role_tool_action(st, p, k, t, ps, &sc, |_, _, _| false);
    assert!(is_role_deny(
        eval("check", &tpol, ActionKind::FileChange, "src/calc.sh", &wp),
        None
    ));
    let d_cmd = eval("check", &tpol, ActionKind::Command, "rm -rf src", &[]);
    assert!(is_role_deny(d_cmd, Some("check_command_not_allowed")));
    let d_ok = eval("check", &tpol, ActionKind::Command, CHECK_CMD, &[]);
    assert_eq!(d_ok, ToolPolicyDecision::Allow);
    ctx.claim_start("check", "check-a1", tester);
    assert!(!run_check(&wt1));
    ctx.mark("check-a1", "failed", "FAILED: calc.sh returned 5");
    leases
        .release(&l1.workspace_id, &pid, "failed")
        .expect("rel1");

    // Bounded-repair budget exhaustion fails closed when repair_attempts >= max_repair_attempts.
    let cap0 = RoleToolPolicy {
        max_repair_attempts: Some(0),
        ..Default::default()
    };
    assert!(is_step_deny(
        ctx.step_dec("fix", builder, &cap0),
        "repair_budget_exhausted"
    ));

    // Attempt 2: fresh worktree + higher generation, repairs bug, passes check & independent review.
    let (wt2, l2, fix_head) = ctx.fix_attempt(2, "feat/ticket-bug-42", "4");
    assert!(l2.generation > l1.generation);
    assert_eq!(repair_attempts(&ctx.goal(), "fix"), 1);
    ctx.claim_start("check", "check-a2", tester);
    assert!(run_check(&wt2));
    let pass_ev = format!("Verified HEAD {fix_head}\npass");
    ctx.mark("check-a2", "succeeded", &pass_ev);

    let rpol = RoleToolPolicy::read_only_reviewer();
    assert!(is_role_deny(
        eval("review", &rpol, ActionKind::FileChange, "src/calc.sh", &wp),
        None
    ));
    assert!(is_step_deny(
        ctx.step_dec("review", builder, &rpol),
        "author_cannot_review"
    ));
    assert!(verify_independent_review(&ctx.goal(), "review", &builder.id).is_err());
    let ind = ctx.step_dec("review", reviewer, &rpol);
    assert!(matches!(ind, StepPolicyDecision::Allow { review: Some(_) }));
    ctx.claim_start("review", "review-a1", reviewer);
    ctx.mark(
        "review-a1",
        "succeeded",
        &format!("Verified HEAD {fix_head}\nLGTM"),
    );
    let kept = ctx.goal().attempts.iter().any(|a| {
        a.task_id == "check-a1"
            && a.state == "failed"
            && a.evidence
                .as_deref()
                .is_some_and(|e| e.contains("returned 5"))
    });
    assert!(kept);

    let act: CapacitySettlement = serde_json::from_str(
        r#"{"actual_input_tokens":3200,"actual_output_tokens":1100,"actual_cost_micros":320000}"#,
    )
    .expect("act");
    let settled = c
        .crew_settle_window_capacity(&pid, &res.reservation_id, act)
        .expect("settle");
    assert_eq!(settled.committed.cost_micros, 320_000);
    leases
        .release(&l2.workspace_id, &pid, "verified")
        .expect("rel2");

    // 4. Push feature branch to bare origin + approve draft PR via fresh Needs You token (#4439).
    git(&wt2, &["push", "origin", "feat/ticket-bug-42"]);
    assert_eq!(rev(&origin, "refs/heads/feat/ticket-bug-42"), fix_head);
    assert_eq!(rev(&origin, "refs/heads/main"), base_head);

    let (lines, _answers) = tokio::sync::mpsc::unbounded_channel();
    c.shell.attach(lines);
    let (live_id, worker) = seed_live_task(&c, &lead.id, &wt2);
    let pr_cmd = "gh pr create --draft --head feat/ticket-bug-42 --base main";
    let hold = hold_cmd(&c, &live_id, &worker, pr_cmd);
    let now = unix_now();
    assert_hold_locked(&c, &hold, now).await;
    let (k, ts, sv) = (
        NeedsYouKind::CouldNotStart,
        "2026-01-01T00:00:00Z",
        "v1:could_not_start:sha256:stale:2026-01-01T00:00:00Z",
    );
    let stale = c
        .crew_needs_you_dismiss_versioned(k, "sha256:stale", Some(ts), Some(sv), "user")
        .unwrap_err();
    assert!(matches!(stale, CoreError::Stale(_)) && stale.status() == 409);

    c.held_grant_for_test(&hold, "fresh-pr-nonce", now);
    let app = |n| c.autopilot_approve_once_at(&hold, n, now);
    let e_bad = app(Some("stale-nonce")).await;
    assert!(matches!(e_bad, Err(CoreError::PresenceRequired)));
    let ok = app(Some("fresh-pr-nonce")).await.expect("ok");
    assert_eq!(ok.state, AutopilotHeldState::Approved);
    let e_used = app(Some("fresh-pr-nonce")).await;
    assert!(matches!(e_used, Err(CoreError::PresenceRequired)));
    c.held_grant_for_test(&hold, "fresh-pr-nonce-2", now);
    let e_dup = app(Some("fresh-pr-nonce-2")).await;
    assert!(matches!(e_dup, Err(CoreError::InvalidTransition { .. })));

    let pr = ForgeMerge {
        task_id: live_id.clone(),
        repo: repo_s,
        remote: "origin".into(),
        branch: "main".into(),
        source: "feat/ticket-bug-42".into(),
        candidate: fix_head.clone(),
        base: base_head,
        combined: None,
        pull: Some(42),
        phase: ForgePhase::Prepared,
        merge_commit: None,
        evidence: Vec::new(),
        note: Some("Draft PR #42 approved".into()),
        merge_sent: false,
        pull_url: Some("https://example.invalid/org/repo/pull/42".into()),
        revision: 0,
    };
    store.add_crew_forge_merge(&pr).expect("add pr");
    let saved = store.crew_forge_merge(&live_id).expect("read").expect("pr");
    assert_eq!(saved.pull, Some(42));
    assert_eq!(saved.phase, ForgePhase::Prepared);
    assert!(!saved.merge_sent);
    ctx.complete_with_delivery(&fix_head);
}

#[tokio::test]
async fn unapproved_release_and_external_reporter_actions_remain_held() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let (origin, repo, base_head) = init_git_fixture(&dir);
    let c = open_core(&data);
    let (pid, _) = seed_project(&c, &repo);
    let repo_s = repo.to_string_lossy().into_owned();
    let lead = fixtures::thread(
        &c,
        ThreadSeed::new(&pid, "Release Guard", "claude", &repo_s),
    );
    let (lines, _answers) = tokio::sync::mpsc::unbounded_channel();
    c.shell.attach(lines);

    let (tid, worker) = seed_live_task(&c, &lead.id, &repo);
    let rel_hold = hold_cmd(&c, &tid, &worker, "make release-prod");
    let rep_hold = hold_cmd(&c, &tid, &worker, "notify-reporter --ticket 42");
    let _rev = fixtures::forge_needs_person(&c, &tid, &repo_s, "Merge needs approval.");

    let sc = scene(&repo, &data, "feat/ticket-bug-42");
    let pol = RoleToolPolicy::default();
    for cmd in [
        "gh release create v1.0.0",
        "mail -s 'Ticket 42 fixed' reporter@example.invalid",
    ] {
        let dec = evaluate_role_tool_action(
            "work",
            &pol,
            ActionKind::Command,
            cmd,
            &[],
            &sc,
            |_, _, _| false,
        );
        assert!(matches!(dec, ToolPolicyDecision::DenyHard(r) if r.id == "N9"));
    }

    let now = unix_now();
    for h in [&rel_hold, &rep_hold] {
        assert_hold_locked(&c, h, now).await;
    }
    let held = c.autopilot_held().expect("held");
    for h in [&rel_hold, &rep_hold] {
        let row = held.items.iter().find(|x| x.id == *h).expect("row");
        assert_eq!(row.state, AutopilotHeldState::Held);
    }
    let s = &c.store;
    let evs = s.crew_autopilot_events(&tid).expect("events");
    assert!(
        !evs.iter()
            .any(|e| matches!(e.kind.as_str(), "approved_once" | "hold_used"))
    );
    let forge = s.crew_forge_merge(&tid).expect("read").expect("forge");
    assert_eq!(forge.phase, ForgePhase::NeedsPerson);
    assert!(forge.merge_commit.is_none() && !forge.merge_sent);
    assert_eq!(rev(&origin, "refs/heads/main"), base_head);
    assert!(git(&origin, &["tag", "--list"]).is_empty());
}
