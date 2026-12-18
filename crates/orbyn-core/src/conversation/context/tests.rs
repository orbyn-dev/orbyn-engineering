use orbyn_contracts::SkillDelivery as Del;
use serde_json::json;

use super::contributors::{
    MAX_SKILL_INVENTORY_SUMMARY_BYTES, SkillPointer, repository_instructions,
    selected_skill_guidance, skill_inventory_summary, stage_contributor,
};
use super::dedup::{SkillSummaryMode as Mode, TurnMode, policy_for};
use super::{
    Completeness as Comp, ContextOrigin as O, ContextStage as S, ContextTrust as T,
    ContributorInput, assemble,
};
use crate::conversation::runs::context_sources::provenance;

fn item(id: &str, stage: S, budget: usize, body: &str) -> ContributorInput {
    stage_contributor(id, stage, O::Host, T::System, budget, Some(body.into()))
}

fn standard_inputs() -> Vec<ContributorInput> {
    let p = policy_for("codex", &[Del::McpSkillServer], TurnMode::Normal);
    let ptr = SkillPointer {
        name: "a-skill".into(),
        origin: "library".into(),
        digest: Some("abc".into()),
    };
    let inst = Some("<orbyn_instructions>A</orbyn_instructions>".into());
    vec![
        item("runtime", S::RuntimeFacts, 512, "<rt/>"),
        repository_instructions(p, inst, 512),
        skill_inventory_summary(&["z-skill", "a-skill"], p.skill_summary),
        item("crew", S::CrewCoordinatorAndRestores, 512, "<c/>"),
        selected_skill_guidance(vec![ptr], 512),
        item("handoff", S::TurnAttachmentsAndHandoff, 512, "<h/>"),
    ]
}

#[test]
fn shuffled_order_is_byte_identical_and_inventory_precedes_selected_skills() {
    let fwd = assemble(standard_inputs(), 8_192);
    let mut rev_in = standard_inputs();
    rev_in.reverse();
    let rev = assemble(rev_in, 8_192);
    let mut rot_in = standard_inputs();
    rot_in.rotate_left(3);
    let rot = assemble(rot_in, 8_192);
    assert_eq!((&fwd.text, &fwd.provenance), (&rev.text, &rev.provenance));
    assert_eq!((&fwd.text, &fwd.provenance), (&rot.text, &rot.provenance));
    let inv = fwd.text.find("<orbyn_skill_inventory").unwrap();
    let sel = fwd.text.find("<orbyn_selected_skills").unwrap();
    assert!(inv < sel);
}

#[test]
fn budget_truncation_handles_multibyte_utf8_and_omission_safely() {
    let first = item("a", S::RuntimeFacts, 17, &"🚀🦀日本語".repeat(8));
    let second = item("b", S::TurnAttachmentsAndHandoff, 64, "overflow");
    let out = assemble(vec![first, second], 17);
    assert!(out.text.len() <= 17);
    let r = &out.provenance.contributors;
    assert!(r[0].included && r[0].completeness == Comp::Partial);
    assert_eq!(r[0].reason, Some("budget_truncated"));
    assert!(!r[1].included && r[1].bytes == 0 && r[1].completeness == Comp::Omitted);
    assert_eq!(r[1].reason, Some("budget_exhausted"));
}

#[test]
fn provider_native_dedup_prevents_duplicate_instructions_and_records_provenance() {
    let del = [Del::NativeSkillRoot, Del::McpSkillServer];
    let claude = policy_for("claude", &del, TurnMode::Normal);
    let native = Some("native_provider_owned");
    assert!(!claude.inject_instructions && claude.skill_summary == Mode::NativeRootBounded);
    assert_eq!(claude.instructions_skip_reason, native);
    let body = Some("<orbyn_instructions>dup</orbyn_instructions>".into());
    let out = assemble(vec![repository_instructions(claude, body, 1024)], 4096);
    assert!(!out.text.contains("<orbyn_instructions>"));
    let rec = &out.provenance.contributors[0];
    assert!(!rec.included && rec.completeness == Comp::Complete && rec.reason == native);
    for (fam, d) in [
        ("codex", Del::McpSkillServer),
        ("acp", Del::McpSkillServer),
        ("opencode", Del::McpSkillServer),
        ("pi", Del::McpSkillServer),
        ("muse", Del::McpSkillServer),
        ("agui", Del::PromptBootstrap),
    ] {
        let n = policy_for(fam, &[d], TurnMode::Normal);
        assert!(n.inject_instructions && n.skill_summary == Mode::BoundedInventorySummary);
        let c = policy_for(fam, &[d], TurnMode::Compact);
        assert!(!c.inject_instructions && c.instructions_skip_reason == Some("compact_turn"));
    }
}

#[test]
fn provenance_never_contains_secret_or_body_text_and_is_backward_compatible() {
    let secret = "sk-live-SUPER_SECRET_TOKEN_9876543210";
    let body = format!("token={secret}");
    let out = assemble(vec![item("f", S::RuntimeFacts, 512, &body)], 1024);
    let prov = serde_json::to_string(&out.provenance).unwrap();
    assert!(!prov.contains(secret) && !prov.contains("token="));
    let mut event = json!({ "schema": 1, "sources": [] });
    provenance::attach(&mut event, None);
    assert!(event.get("provenance").is_none());
    provenance::attach(&mut event, Some(&out.provenance));
    let event_json = serde_json::to_string(&event).unwrap();
    assert!(event.get("provenance").is_some() && !event_json.contains(secret));
}

#[test]
fn skill_inventory_summary_stays_bounded_and_deterministic_across_scales() {
    let mode = Mode::BoundedInventorySummary;
    for count in [0usize, 50, 500, 5_000] {
        let names: Vec<String> = (0..count).map(|i| format!("skill-{i:05}")).collect();
        let mut rev = names.clone();
        rev.reverse();
        let a = assemble(vec![skill_inventory_summary(&names, mode)], 8_192);
        let b = assemble(vec![skill_inventory_summary(&rev, mode)], 8_192);
        assert!(a.text.len() <= MAX_SKILL_INVENTORY_SUMMARY_BYTES);
        assert_eq!((&a.text, &a.provenance), (&b.text, &b.provenance));
        assert!(a.text.contains(&format!("count=\"{count}\"")));
    }
}
