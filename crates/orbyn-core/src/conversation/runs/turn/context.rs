//! Live turn bridge to ordered context contributors (`context.assemble.v1`).

use orbyn_contracts::SkillDelivery;

use crate::conversation::context::contributors::{
    MAX_SELECTED_SKILL_GUIDANCE_BYTES, SkillPointer, repository_instructions,
    selected_skill_guidance, skill_inventory_summary, stage_contributor,
};
use crate::conversation::context::dedup::{TurnMode, policy_for};
use crate::conversation::context::{
    AssembledContext, ContextOrigin as O, ContextStage as S, ContextTrust as T, ContributorInput,
    assemble,
};
use crate::project::instructions::MAX_INJECTED_INSTRUCTION_BYTES;
use crate::tools::skills_pin::RunSkills;

use super::super::RunContext;

pub(crate) const TURN_CONTEXT_BUDGET_BYTES: usize = 96 * 1024;
const ACCEPT_STEP_NOTE: &str = "If you accept the assigned plan step, call crew_accept_step with no arguments before working on it. Do not acknowledge a step you cannot accept. This acknowledgment grants no permissions, changes no progress and does not replace crew_report.";

fn runtime_facts(run: &RunContext<'_>) -> String {
    let dirty = if run.dirty { " with local edits" } else { "" };
    let lib = format!("{} at {}{dirty}", run.library.display(), run.revision);
    let mut out = String::from("<orbyn_runtime_facts>\n");
    if run.library_thread {
        out.push_str(&format!("Checkout: library {lib}. Leave repo/ alone.\n"));
    } else {
        let br = run.branch.unwrap_or(if run.checkout_revision.is_some() {
            "a detached HEAD"
        } else {
            "no branch"
        });
        let rev = run
            .checkout_revision
            .map_or_else(String::new, |r| format!(" at {r}"));
        let cwd = run.checkout.display();
        out.push_str(&format!("Checkout: {cwd} on {br}{rev}.\nLibrary: {lib}.\n"));
        if run.target_root != run.checkout {
            out.push_str(&format!("Worktree of {}.\n", run.target_root.display()));
        }
        if run.runs_at_library {
            out.push_str(&format!("Use paths under {cwd}.\n"));
        }
        let g = crate::source_control::attribution::run_context_guidance(run.coauthor_attribution);
        if !g.is_empty() {
            out.push_str(&format!("{}\n", g.trim_end()));
        }
    }
    if run.skill_tools {
        out.push_str("Link PRs/issues with orbyn_pull_link/orbyn_issue_link.\n");
    }
    out.push_str("</orbyn_runtime_facts>");
    out
}

fn contrib(
    id: &str,
    stage: S,
    priority: u16,
    origin: O,
    trust: T,
    cap: usize,
    body: Option<String>,
) -> ContributorInput {
    let mut item = stage_contributor(id, stage, origin, trust, cap, body);
    item.priority = priority;
    item
}

/// Assemble a single-path turn context via ordered, budgeted contributors.
#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble_turn_context(
    run: &RunContext<'_>,
    engine_family: &str,
    skill_delivery: &[SkillDelivery],
    is_compact: bool,
    injected_instructions: Option<&str>,
    pinned_skills: Option<&RunSkills>,
    (app_note, held_messages, accept_step_note): (Option<&str>, Option<&str>, bool),
) -> AssembledContext {
    let mode = if is_compact {
        TurnMode::Compact
    } else {
        TurnMode::Normal
    };
    let policy = policy_for(engine_family, skill_delivery, mode);
    let inv: Vec<&str> = match pinned_skills {
        Some(pin) => pin.entries().map(|s| s.name.as_str()).collect(),
        None => run.route.selection.iter().map(String::as_str).collect(),
    };
    let files = (!run.files.is_empty()).then(|| {
        let list: Vec<_> = run
            .files
            .iter()
            .map(|f| format!("- {}", f.display()))
            .collect();
        format!("Attached files:\n{}", list.join("\n"))
    });
    let (rt, inst) = (
        Some(runtime_facts(run)),
        injected_instructions.map(str::to_owned),
    );
    let (cs, ts, pd) = (
        S::CrewCoordinatorAndRestores,
        S::TurnAttachmentsAndHandoff,
        T::ProjectData,
    );
    let (held, coord) = (
        held_messages.map(str::to_owned),
        run.crew_coordinator.map(str::to_owned),
    );
    let computer_use = crate::plugins::dedup_computer_use(run.crew_coordinator, run.computer_use)
        .map(str::to_owned);
    let step = accept_step_note.then(|| ACCEPT_STEP_NOTE.to_owned());
    let (handoff, note) = (
        run.handoff.map(|h| format!("Handoff:\n{h}")),
        app_note.map(str::to_owned),
    );
    let mut items = vec![
        contrib("runtime", S::RuntimeFacts, 0, O::Host, T::System, 4096, rt),
        contrib(
            "computer_use",
            S::RuntimeFacts,
            10,
            O::Host,
            T::System,
            4096,
            computer_use,
        ),
        repository_instructions(policy, inst, MAX_INJECTED_INSTRUCTION_BYTES),
        skill_inventory_summary(&inv, policy.skill_summary),
        contrib("crew_held_messages", cs, 0, O::Crew, T::System, 24576, held),
        contrib("crew_coordinator", cs, 10, O::Crew, T::System, 24576, coord),
        contrib("turn_accept_step", ts, 0, O::Session, T::System, 1024, step),
        contrib("turn_files", ts, 5, O::Session, pd, 4096, files),
        contrib("turn_handoff", ts, 10, O::Session, pd, 16384, handoff),
        contrib("turn_app_note", ts, 20, O::Session, pd, 8192, note),
    ];
    if run.route.limited && !run.route.selection.is_empty() {
        let ptrs = run
            .route
            .selection
            .iter()
            .map(|n| {
                let p = pinned_skills.and_then(|pin| pin.get(n));
                SkillPointer {
                    name: n.clone(),
                    origin: p.map_or("library", |s| s.origin.as_str()).to_owned(),
                    digest: p.map(|s| s.body_digest.clone()),
                }
            })
            .collect();
        let cap = MAX_SELECTED_SKILL_GUIDANCE_BYTES;
        items.push(selected_skill_guidance(ptrs, cap));
    }
    assemble(items, TURN_CONTEXT_BUDGET_BYTES)
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::SkillDelivery as Del;

    use super::{TURN_CONTEXT_BUDGET_BYTES, assemble_turn_context};
    use crate::app::kernel::CONTEXT_ASSEMBLE_KEY;
    use crate::app::{Core, CoreConfig};
    use crate::conversation::context::contributors::MAX_SKILL_INVENTORY_SUMMARY_BYTES;
    use crate::conversation::context::{Completeness, ContextProvenance, ContributorReceipt};
    use crate::conversation::runs::context_sources::{self, Injection};
    use crate::conversation::runs::{RunContext, run_context};
    use crate::tools::skills::SkillRoute;

    fn rec<'a>(p: &'a ContextProvenance, id: &str) -> &'a ContributorReceipt {
        p.contributors.iter().find(|c| c.id == id).unwrap()
    }

    fn run_for<'a>(
        dir: &'a std::path::Path,
        r: &'a SkillRoute,
        branch: Option<&'a str>,
        crew_coordinator: Option<&'a str>,
    ) -> RunContext<'a> {
        RunContext {
            library: dir,
            revision: "r1",
            dirty: false,
            target_root: dir,
            checkout: dir,
            branch,
            checkout_revision: Some("abc1234"),
            runs_at_library: false,
            library_thread: false,
            route: r,
            skill_tools: true,
            coauthor_attribution: false,
            files: &[],
            handoff: Some("prev"),
            crew_coordinator,
            computer_use: None,
        }
    }

    #[test]
    fn turn_selector_rollback_dedup_and_scale_parity() {
        let dir = crate::testing::TempDir::new();
        let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        cfg.crew_confine_workers = false;
        let mut core = Core::open(cfg).unwrap();
        let route = SkillRoute {
            native: false,
            selection: vec!["z".into(), "a".into()],
            limited: true,
        };
        let go = |r: &RunContext<'_>, f, d, i| {
            assemble_turn_context(r, f, d, false, i, None, (None, None, false))
        };
        let run = run_for(dir.path(), &route, Some("main"), Some("<crew/>"));
        let secret = "sk-live-DO_NOT_LEAK_999";
        let inst = format!("<orbyn_instructions>{secret}</orbyn_instructions>");
        assert!(!core.kernel_context_selected());
        core.config.kernel_reads = vec![CONTEXT_ASSEMBLE_KEY.into()];
        assert!(core.kernel_context_selected());
        let out = go(&run, "codex", &[Del::McpSkillServer], Some(&inst));
        assert!(!out.text.contains("<orbyn_context>"));
        let inv_pos = out.text.find("<orbyn_skill_inventory").unwrap();
        let sel_pos = out.text.find("<orbyn_selected_skills").unwrap();
        assert!(inv_pos < sel_pos);
        let inj = |attempt, context| Injection {
            worker: "w1",
            attempt,
            task: None,
            engine: "codex",
            sender: "person",
            checkout: dir.path(),
            scope_hints: &[],
            brief: "hi",
            context,
            context_sent: true,
            skills: None,
            explicit_skills: Some(&route.selection),
            injected: None,
        };
        let p = Some(&out.provenance);
        let ev1 =
            context_sources::build_with_provenance(&core.store, &inj("r1", &out.text), p).unwrap();
        assert!(ev1["schema"] == 1 && ev1.get("provenance").is_some());
        assert!(!serde_json::to_string(&ev1).unwrap().contains(secret));
        core.config.kernel_reads.clear();
        assert!(!core.kernel_context_selected());
        let legacy = run_context(&run);
        assert!(legacy.contains("<orbyn_context>") && !legacy.contains("<orbyn_runtime_facts>"));
        let ev2 =
            context_sources::build_with_provenance(&core.store, &inj("r2", &legacy), None).unwrap();
        assert!(ev2["schema"] == 1 && ev2.get("provenance").is_none());
        let claude = go(&run, "claude", &[Del::NativeSkillRoot], Some(&inst));
        assert!(!claude.text.contains("<orbyn_instructions>"));
        let r = rec(&claude.provenance, "repository_instructions");
        assert!(!r.included && r.completeness == Completeness::Complete);
        assert_eq!(r.reason, Some("native_provider_owned"));

        for count in [0usize, 50, 500, 5_000] {
            let scaled = SkillRoute {
                native: false,
                selection: (0..count).map(|i| format!("skill-{i:05}")).collect(),
                limited: false,
            };
            let r = run_for(dir.path(), &scaled, Some("main"), None);
            let s = go(&r, "codex", &[Del::McpSkillServer], None);
            assert!(s.text.len() <= TURN_CONTEXT_BUDGET_BYTES);
            let inv = rec(&s.provenance, "skill_inventory_summary");
            assert!(inv.bytes <= MAX_SKILL_INVENTORY_SUMMARY_BYTES);
        }
    }

    #[test]
    fn held_messages_and_detached_head_are_preserved_under_large_coordinator() {
        let dir = crate::testing::TempDir::new();
        let route = SkillRoute {
            native: false,
            selection: vec![],
            limited: false,
        };
        let (big_coord, big_held) = ("C".repeat(20 * 1024), "H".repeat(18 * 1024));
        let run = run_for(dir.path(), &route, None, Some(&big_coord));
        let d = [Del::McpSkillServer];
        let ex = (None, Some(big_held.as_str()), true);
        let out = assemble_turn_context(&run, "codex", &d, false, None, None, ex);
        assert!(out.text.contains("on a detached HEAD at abc1234."));
        let held = rec(&out.provenance, "crew_held_messages");
        let step = rec(&out.provenance, "turn_accept_step");
        assert!(held.included && held.completeness == Completeness::Complete);
        assert_eq!(held.bytes, big_held.len());
        assert!(step.included && step.completeness == Completeness::Complete);
    }

    #[test]
    fn solo_turn_context_injects_computer_use_and_omits_for_workers_or_off() {
        use orbyn_contracts::{ComputerMode, ComputerUseConfig};

        use crate::agents::driver::RunKind;
        use crate::store::{NewProject, NewThread};

        let dir = crate::testing::TempDir::new();
        let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        cfg.crew_confine_workers = false;
        let core = Core::open(cfg).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: dir.path().to_str().unwrap(),
                name: "solo",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let make_thread = |title: &str, relation: Option<&str>| {
            core.store
                .create_thread(NewThread {
                    project_id: project.id.clone(),
                    title: title.into(),
                    engine: "codex".into(),
                    model: None,
                    cwd: dir.path().to_str().unwrap().into(),
                    worktree: None,
                    skill_profile: None,
                    parent_thread_id: None,
                    relation: relation.map(str::to_owned),
                    scratch: false,
                })
                .unwrap()
        };
        let solo = make_thread("solo", None);
        let worker = make_thread("worker", Some("crew_worker"));
        let subagent = make_thread("subagent", Some("subagent"));
        let route = SkillRoute {
            native: false,
            selection: vec![],
            limited: false,
        };
        let d = [Del::McpSkillServer];
        let ex = (None, None, false);

        // Off / disabled by default: omitted everywhere.
        assert!(
            core.runs
                .turn_computer_use_context(Some(&core), &solo, &RunKind::Turn, None)
                .is_none()
        );
        let off_run = run_for(dir.path(), &route, Some("main"), None);
        assert!(!run_context(&off_run).contains("<computer_use>"));
        assert!(
            !assemble_turn_context(&off_run, "codex", &d, false, None, None, ex)
                .text
                .contains("<computer_use>")
        );

        // GuideOnly: present in Solo legacy & kernel contexts, omitted for workers/subagents/compact.
        core.set_computer_use_config(ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::GuideOnly,
            ..ComputerUseConfig::default()
        })
        .unwrap();
        let guide = core
            .runs
            .turn_computer_use_context(Some(&core), &solo, &RunKind::Turn, None)
            .expect("GuideOnly should inject <computer_use> on Solo thread");
        assert!(guide.contains("Guide-only") && guide.contains("computer_observe_window"));
        assert!(!guide.contains("computer_ax_action"));
        assert!(!guide.contains("Delegated Crew bots are barred"));
        assert!(
            core.runs
                .turn_computer_use_context(Some(&core), &worker, &RunKind::Turn, None)
                .is_none()
        );
        assert!(
            core.runs
                .turn_computer_use_context(Some(&core), &subagent, &RunKind::Turn, None)
                .is_none()
        );
        assert!(
            core.runs
                .turn_computer_use_context(Some(&core), &solo, &RunKind::Compact, None)
                .is_none()
        );
        let mut guide_run = run_for(dir.path(), &route, Some("main"), None);
        guide_run.computer_use = Some(&guide);
        let legacy = run_context(&guide_run);
        assert_eq!(legacy.matches("<computer_use>").count(), 1, "{legacy}");
        let kernel = assemble_turn_context(&guide_run, "codex", &d, false, None, None, ex);
        assert_eq!(
            kernel.text.matches("<computer_use>").count(),
            1,
            "{}",
            kernel.text
        );
        assert!(rec(&kernel.provenance, "computer_use").included);

        // Zero duplication when crew_coordinator already includes <computer_use>.
        let chief_block =
            format!("<chief_of_staff_coordinator>\n{guide}\n</chief_of_staff_coordinator>");
        assert!(
            core.runs
                .turn_computer_use_context(Some(&core), &solo, &RunKind::Turn, Some(&chief_block))
                .is_none()
        );
        guide_run.crew_coordinator = Some(&chief_block);
        assert_eq!(run_context(&guide_run).matches("<computer_use>").count(), 1);
        let dedup_kernel = assemble_turn_context(&guide_run, "codex", &d, false, None, None, ex);
        assert_eq!(dedup_kernel.text.matches("<computer_use>").count(), 1);
        assert!(!rec(&dedup_kernel.provenance, "computer_use").included);

        // Controlled: includes desktop/browser action tools.
        core.set_computer_use_config(ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Controlled,
            ..ComputerUseConfig::default()
        })
        .unwrap();
        let controlled = core
            .runs
            .turn_computer_use_context(Some(&core), &solo, &RunKind::Turn, None)
            .expect("Controlled should inject <computer_use> on Solo thread");
        assert!(controlled.contains("Controlled"));
        for tool in [
            "computer_ax_action",
            "computer_pointer",
            "computer_browser_navigate",
            "computer_browser_click",
            "computer_desktop",
        ] {
            assert!(controlled.contains(tool), "{tool} missing: {controlled}");
        }
    }
}
