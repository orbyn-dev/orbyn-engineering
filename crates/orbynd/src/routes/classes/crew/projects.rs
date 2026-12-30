//! Project- and thread-scoped Crew `Person` rows: pinned refs, worker provider, settings and
//! selection, futures, counterexamples, decisions, continuity, profile, and thread bots/deliverables.

pub(super) const PERSON: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/crew/projects/{id}/pinned-ref/confirm",
        "Crew write behind local_only: the person confirms the project's default-branch commit that class rules are read from",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/pinned-ref/reset",
        "Crew write behind local_only: the person clears the project's remembered default-branch commit",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/window-capacity/pause",
        "Crew write behind local_only: the person pauses or resumes operating-window admission for a project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/worker-provider/set",
        "Crew write behind local_only: the person chooses whether a project's workers stay on the lead's provider or may go to any allowed one",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/rule-proposals",
        "Crew Project Rules: person key, local only, Preview, propose a reviewable project-scoped rule from a verified failure and human correction",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/rule-proposals/{proposal_id}/approve",
        "Crew Project Rules: person key, local only, Preview, human-only approval of a pending project rule proposal",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/rule-proposals/{proposal_id}/reject",
        "Crew Project Rules: person key, local only, Preview, human-only rejection of a pending project rule proposal",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/rule-proposals/{proposal_id}/disable",
        "Crew Project Rules: person key, local only, Preview, human-only retirement/disabling of an approved project rule",
    ),
    (
        "PUT",
        "/api/crew/settings",
        "Crew write behind local_only: the person updates global Crew defaults and default bot roster",
    ),
    (
        "PUT",
        "/api/crew/settings/default-roster/bots/{bot_id}/selection",
        "Crew write behind local_only: the person saves one default-roster bot's version 2 selection record after live-list validation and mirrors the legacy fields",
    ),
    (
        "DELETE",
        "/api/crew/settings/default-roster/bots/{bot_id}/selection",
        "Crew write behind local_only: the person clears one default-roster bot's version 2 selection record so its legacy fields resolve again",
    ),
    (
        "PUT",
        "/api/crew/projects/{id}/futures",
        "Crew Futures: person key, local only, Preview, acknowledge legacy enable requests and reject disable requests",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/preview",
        "Crew Futures: person key, local only, Preview, freeze a bounded experiment in a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/rehearsal",
        "Crew Futures: person key, local only, Preview, run a bounded disposable SQLite future-state rehearsal without touching live user profiles",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/{experiment}/start",
        "Crew Futures: person key, local only, Preview, start only the matching frozen input",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/{experiment}/decide",
        "Crew Futures: person key, local only, Preview, record an owner choice against the current input digest",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/futures/{experiment}/cancel",
        "Crew Futures: person key, local only, Preview, cancel one experiment belonging to this project",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/futures/{experiment}",
        "Crew Futures: person key, local only, Preview, delete a stopped experiment belonging to this project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios",
        "Crew Counterexamples: person key, local only, Preview, create a declarative scenario in a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/retention",
        "Crew Counterexamples: person key, local only, Preview, trim oldest terminal rows to explicit caps with dry-run and audit",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/revise",
        "Crew Counterexamples: person key, local only, Preview, append one scenario revision",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/accept",
        "Crew Counterexamples: person key, local only, Preview, accept a draft scenario version",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/retire",
        "Crew Counterexamples: person key, local only, Preview, retire the current scenario version",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}/run",
        "Crew Counterexamples: person key, local only, Preview, admit one bounded run for the current scenario version",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/scenarios/{scenario}",
        "Crew Counterexamples: person key, local only, Preview, delete a scenario family with no active finding",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/runs/{run}/cancel",
        "Crew Counterexamples: person key, local only, Preview, cancel a live run and signal its runner",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/runs/{run}",
        "Crew Counterexamples: person key, local only, Preview, delete one finished run with no finding",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/assign",
        "Crew Counterexamples: person key, local only, Preview, assign one repair owner and an independent verifier",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/verify",
        "Crew Counterexamples: person key, local only, Preview, record an independent verification verdict",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}/dismiss",
        "Crew Counterexamples: person key, local only, Preview, dismiss a finding without recording policy",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/findings/{finding}",
        "Crew Counterexamples: person key, local only, Preview, delete one terminal finding",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/comparisons",
        "Crew Counterexamples: person key, local only, Preview, start a four-version comparison over relevant candidate pairs",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}/decide",
        "Crew Counterexamples: person key, local only, Preview, answer a comparison question; only choosing fix 1 or fix 2 records a project rule",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}/cancel",
        "Crew Counterexamples: person key, local only, Preview, cancel a live comparison and signal its runner",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/counterexamples/comparisons/{comparison}",
        "Crew Counterexamples: person key, local only, Preview, delete one settled comparison not bound to Reality",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/immunity/rules/{rule_id}/decide",
        "Crew Counterexamples: person key, local only, Preview, accept, reject or retire a Bug Immunity rule",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/counterexamples/immunity/evaluate",
        "Crew Counterexamples: person key, local only, Preview, evaluate a Bug Immunity rule against a target capability",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions",
        "Crew Decisions: person key, local only, Preview, record a versioned project decision in a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/supersede",
        "Crew Decisions: person key, local only, Preview, supersede an active decision version atomically",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/evidence",
        "Crew Decisions: person key, local only, Preview, attach revision-bound verification evidence to a decision",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/decisions/{decision_id}/intent-debug",
        "Crew Decisions: person key, local only, Preview, run a strictly read-only architectural intent investigation on a project decision",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/decisions/{decision_id}",
        "Crew Decisions: person key, local only, Preview, hard-delete a project decision and cascade derived rows",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/policy",
        "Crew Continuity: person key, local only, Preview, configure strict or explicitly authorized fallback targets for a bot in a trusted project",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/resume",
        "Crew Continuity: person key, local only, Preview, explicitly resume a paused worker checkpoint",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/continuity/checkpoints/{checkpoint_id}/abandon",
        "Crew Continuity: person key, local only, Preview, abandon a worker checkpoint",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/continuity/holds/{hold_id}",
        "Crew Continuity: person key, local only, Preview, clear a persisted provider hold early",
    ),
    (
        "PUT",
        "/api/crew/projects/{id}/profile",
        "Crew write behind local_only: the person confirms or updates a project's Crew profile and bot roster",
    ),
    (
        "DELETE",
        "/api/crew/projects/{id}/profile",
        "Crew write behind local_only: the person resets a project's Crew profile to the global defaults",
    ),
    (
        "POST",
        "/api/crew/projects/{id}/profile/probe",
        "Crew write behind local_only: the person triggers SetupProber to propose a project's Crew profile",
    ),
    (
        "PUT",
        "/api/crew/projects/{project_id}/bots/{bot_id}/selection",
        "Crew write behind local_only: saves one bot's version 2 model/effort/option selection after validation against the provider's live list and mirrors the legacy fields",
    ),
    (
        "DELETE",
        "/api/crew/projects/{project_id}/bots/{bot_id}/selection",
        "Crew write behind local_only: clears one bot's version 2 selection record so its legacy fields resolve again",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/channel/post",
        "Crew write behind local_only: the person posts and routes a message through a Chief of Staff thread channel",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/bots/{bot_id}/messages",
        "Crew write behind local_only: the person messages one Crew bot directly in its own conversation without a Chief of Staff turn",
    ),
    (
        "PATCH",
        "/api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}",
        "Crew write behind local_only: the person edits the prompt of a direct bot message still waiting in the queue",
    ),
    (
        "DELETE",
        "/api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}",
        "Crew write behind local_only: the person removes a queued direct bot message before it starts, marking it declined",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/bots/{bot_id}/stop",
        "Crew write behind local_only: the person stops one delegated Crew bot on a thread without cancelling Chief of Staff",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/goal",
        "Crew write behind local_only: a person pauses, resumes or stops the identified goal in a Team thread",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/goal/start",
        "Crew write behind local_only: a person admits a goal in an interactive Team thread without changing permissions",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/session/deliverables",
        "Crew write behind local_only: the person presents a selected final file for a task in the thread session view",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/session/deliverables/remove",
        "Crew write behind local_only: the person removes one presented deliverable from the thread session view",
    ),
    (
        "POST",
        "/api/crew/threads/{id}/stop-all",
        "Crew write behind local_only: the person stops all delegated Crew bots and clears queued bot tasks on a thread",
    ),
    (
        "PUT",
        "/api/crew/threads/{id}/comms-mode",
        "Crew write behind local_only: the person sets or clears a thread's Chief communication mode override",
    ),
];
