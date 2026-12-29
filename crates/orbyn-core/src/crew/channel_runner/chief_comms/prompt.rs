//! Concise Quiet Chief (`tool_only`) system prompt addendum, aligned tool `next_step`
//! guidance, and internal Case-4 nudge prompt helpers (`#4668` / `#4672`).

use crate::store::CHIEF_NUDGE_TAG_PREFIX;

/// Maximum byte budget for the Quiet Chief prompt addendum so `<chief_of_staff_coordinator>`
/// stays well below the 24,576-byte coordinator contributor cap.
pub const MAX_CHIEF_TOOL_ONLY_PROMPT_BYTES: usize = 1_536;

const _: () = assert!(CHIEF_TOOL_ONLY_COMMS_BLOCK.len() <= MAX_CHIEF_TOOL_ONLY_PROMPT_BYTES);

/// Auto-wake coordination bullet used in `ToolOnly` mode instead of prose-based kickoff guidance.
pub(crate) const CHIEF_TOOL_ONLY_AUTO_WAKE_LINE: &str = "\
- **Auto-wake (do NOT poll):** After dispatching all ready workers via `crew_delegate`, \
optionally send a brief kickoff via `crew_tell_user(kind=\"update\", ...)` (or stay silent \
on intermediate handoffs) and **end your turn immediately**. Do **NOT** poll or block with \
`orbyn_thread_wait`, `sleep`, or repeated status reads — Orbyn automatically wakes you in a \
follow-up turn with a consolidated `<crew-bot-results>` summary once every bot delegated in \
this turn settles. An active Crew goal can wake earlier when a prerequisite unlocks more work. \
Check current attempts before assigning new work. Leave running siblings alone.\n";

/// Mandatory Quiet Chief communication contract appended inside `<chief_of_staff_coordinator>`
/// strictly when the admitted run's committed mode is `ChiefCommsMode::ToolOnly`.
pub(crate) const CHIEF_TOOL_ONLY_COMMS_BLOCK: &str = "\
\nUser communication (`tool_only` mode — **MANDATORY**):\n\
- **Private vs public boundary:** Normal assistant prose, thinking, and tool calls stay private \
in the Coordinator Work Log. The person ONLY sees messages sent through `crew_tell_user`.\n\
- **Kinds (strict):**\n\
  - `update`: brief kickoff or milestone note while delegated work continues.\n\
  - `question`: blocking decision needed from the person — end your turn right after.\n\
  - `final`: complete answer or outcome (including quick direct answers without bots).\n\
- **Quiet intermediate wakes:** On `<crew-bot-results>` wakes when siblings are still running \
or you immediately dispatch follow-up bots, stay silent unless a milestone warrants `update`.\n\
- **No redundant closing prose:** After `crew_tell_user(kind=\"final\" | \"question\")`, stop \
without repeating the reply in normal text.\n\
- **Crew Goals:** Pair `crew_delegate(action=\"ask\")` with `crew_tell_user(kind=\"question\")` \
and `crew_delegate(action=\"complete\")` with `crew_tell_user(kind=\"final\")`.\n\
- **Citations & hygiene:** Pass relevant bot IDs in `worker_refs` when summarizing workers. \
In Code Mode, call `tools.orbyn_engineering.crew_tell_user`. Never include secrets or internal \
XML tags (`<crew-...>`) in `crew_tell_user`.\n";

/// Internal bounded Case-4 nudge enqueued at most once per parent human turn when Chief ends
/// an idle `tool_only` turn with zero `crew_tell_user` calls and zero post-tool prose.
pub(crate) const CHIEF_EMPTY_NUDGE_PROMPT: &str = "<crew-chief-nudge trust=\"data\">You ended \
your turn without calling crew_tell_user and no delegated workers are running. Send a concise \
status or answer to the person using crew_tell_user now.</crew-chief-nudge>";

/// True when `prompt` is an internal Case-4 Chief nudge turn.
pub(crate) fn is_chief_nudge_prompt(prompt: &str) -> bool {
    prompt.trim_start().starts_with(CHIEF_NUDGE_TAG_PREFIX)
}

/// Mode-aware `next_step` hint returned by `crew_delegate`.
pub(crate) fn delegate_next_step(
    goal_step: bool,
    auto_wake: bool,
    tool_only: bool,
) -> &'static str {
    if goal_step {
        "Dispatch any other independent ready steps now. End this turn once the batch is queued. Wait for the consolidated result without polling."
    } else if auto_wake && tool_only {
        "Dispatch any other independent ready tasks now. Orbyn will automatically wake you in a follow-up turn with <crew-bot-results> once all bots delegated in this turn settle. Call crew_tell_user(kind=\"update\", ...) if the person needs a brief kickoff note, or stay silent if this is an intermediate handoff; then end this turn immediately. Do NOT poll with orbyn_thread_wait."
    } else if auto_wake {
        "Dispatch any other independent ready tasks now. Orbyn will automatically wake you in a follow-up turn with <crew-bot-results> once all bots delegated in this turn settle. Briefly tell the user what you delegated and end this turn; do NOT poll with orbyn_thread_wait."
    } else {
        "Delegated helper task queued."
    }
}

/// Mode-aware `next_step` hint returned when Crew Goal delivery enters a held state.
pub(crate) fn goal_held_next_step(tool_only: bool) -> &'static str {
    if tool_only {
        "Delivery is on hold. Now call crew_tell_user(kind=\"question\", ...) to tell the person why and wait for Resume, then end your turn."
    } else {
        "Delivery is on hold. Tell the person why and wait for Resume."
    }
}

/// Mode-aware `next_step` hint returned by Crew Goal `action=ask` / `action=complete` / others.
pub(crate) fn goal_outcome_next_step(goal_state: &str, tool_only: bool) -> &'static str {
    if goal_state == "paused" {
        if tool_only {
            "Now call crew_tell_user(kind=\"question\", ...) to deliver the question and recommended choice to the person, then end your turn and wait for them to resume."
        } else {
            "Give the person the question and recommended choice. Wait for them to resume."
        }
    } else if goal_state == "completed" {
        if tool_only {
            "Now call crew_tell_user(kind=\"final\", ...) to deliver the verified goal outcome to the person, then end your turn."
        } else {
            "Report the verified goal outcome."
        }
    } else {
        "Dispatch every independent ready step in this turn. End after the batch, not after its first call."
    }
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{AgUiEvent, ChiefCommsMode, CrewBotRole, EngineTier};

    use super::*;
    use crate::crew::channel_runner::chief_comms::tests::{ready_project, reg, thread};
    use crate::crew::channel_runner::tests::{TempDir, stub_core};

    #[tokio::test]
    async fn prompt_and_tool_next_step_alignment_and_bot_outcome_suppression() {
        assert!(CHIEF_TOOL_ONLY_COMMS_BLOCK.len() <= MAX_CHIEF_TOOL_ONLY_PROMPT_BYTES);
        let dir = TempDir::new();
        let core = stub_core(&dir, Vec::new());
        reg(&core, "claude", "claude", EngineTier::Native, true);
        let lead = thread(&core, &ready_project(&core, &dir), "claude", None);

        let old = "briefly tell the user what you delegated";
        let std_ctx = core
            .chief_of_staff_context_for_mode(&lead, ChiefCommsMode::Standard)
            .unwrap();
        assert!(std_ctx.contains(old) && !std_ctx.contains("User communication (`tool_only` mode"));

        let to_ctx = core
            .chief_of_staff_context_for_mode(&lead, ChiefCommsMode::ToolOnly)
            .unwrap();
        assert!(to_ctx.len() < 24_576 && !to_ctx.contains(old));
        for n in [
            "crew_tell_user",
            "`update`",
            "`question`",
            "`final`",
            "action=\"ask\"",
            "action=\"complete\"",
            "worker_refs",
            "tools.orbyn_engineering.crew_tell_user",
        ] {
            assert!(to_ctx.contains(n), "missing {n}");
        }
        let q = "crew_tell_user(kind=\"question\"";
        assert!(
            delegate_next_step(false, true, true).contains("crew_tell_user(kind=\"update\"")
                && delegate_next_step(false, true, false).contains("Briefly tell the user")
                && goal_held_next_step(true).contains(q)
                && goal_outcome_next_step("paused", true).contains(q)
                && goal_outcome_next_step("completed", true).contains("kind=\"final\"")
                && !goal_outcome_next_step("completed", false).contains("crew_tell_user")
        );

        for (mode, task_id, want_results, want_msgs) in [
            (ChiefCommsMode::ToolOnly, "t-to", 1, 0),
            (ChiefCommsMode::Standard, "t-std", 2, 1),
        ] {
            core.set_thread_chief_comms_mode(&lead.id, Some(mode))
                .unwrap();
            core.post_bot_outcome_to_parent(crate::crew::channel_runner::drain::BotOutcomePost {
                parent_thread_id: &lead.id,
                bot_id: "builder",
                bot_name: "Builder",
                role: CrewBotRole::Builder,
                task_id,
                child_thread_id: None,
                child_run: None,
                worktree: None,
                status: "Done",
                summary: Some("Built cleanly"),
                error: None,
                review_gate: None,
                caller_run_id: None,
            });
            let bot_results = core
                .store
                .events_after(&lead.id, 0, 200)
                .unwrap()
                .into_iter()
                .filter(|r| matches!(&r.event, AgUiEvent::Custom { name, .. } if name == "crew.bot_result"))
                .count();
            let msgs = core.store.thread_messages(&lead.id, 20).unwrap().len();
            assert_eq!((bot_results, msgs), (want_results, want_msgs));
        }
        core.runs.shutdown().await;
    }
}
