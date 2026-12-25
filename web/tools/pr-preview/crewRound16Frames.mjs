// DEVELOPMENT ONLY. Round-16 design captures for W5's Chief monitoring delivery record: the
// reachable Chief-thread SessionPanel "Monitoring record" (delivered/cleared rows + record note)
// and the Context source row. Uses the mock crew-goals t-done session view (view.monitoring).
import { click, crewSessionFixtures } from "./crewSessionFrames.mjs";

const { sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute, workerEvents } = crewSessionFixtures;
const wakeAt = new Date(2026, 11, 16, 10, 41, 0).toISOString();
const wakeEvent = {
  seq: 99, thread_id: "w-build", run_id: "run-1", ts: wakeAt,
  event: {
    type: "CUSTOM", name: "crew.wake_suppressed",
    value: {
      schema: 1, edge: "ci_recheck", reason: "redundant_unchanged",
      recheck: 1, next_check_secs: 60, useful_work: true, authority_recheck: true,
      at: wakeAt,
    },
  },
};
const wakeWorkerEventsRoute = { route: "**/api/threads/w-build/events*", events: [...workerEvents, wakeEvent] };
const scrollTo = (top) => ({ do: "scroll", selector: ".crew-sp-scroll", top });
const hoverRow = (text) => ({ do: "hover", selector: ".crew-sp-row", text });
const openSessionDetails = [
  click("button", "Session", { exact: true }),
  { do: "focus", selector: ".crew-sp-scroll summary" },
  { do: "press", key: "Enter" },
  scrollTo(99999),
];
const openExplainTimeline = [
  click("button", "Session", { exact: true }),
  click("button", "Open conversation", { exact: true }),
  click("button", "Explain execution", { prefix: true }),
  click("tab", "Timeline"),
  { do: "scroll", selector: ".crew-explain-panel", top: 99999 },
];

export const crewRound16Frames = {
  // Wake suppression diagnostics: the Session Details record and Explain Timeline skip row,
  // captured before (crew-goals / plain worker log) and after (crew-wake-suppression fixture).
  "crew-wake-suppression-details-before": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    steps: openSessionDetails,
    wait: 1500,
  },
  "crew-wake-suppression-details": {
    route: "#/threads/t-done",
    scenario: "crew-wake-suppression",
    steps: openSessionDetails,
    wait: 1500,
  },
  "crew-wake-suppression-timeline-before": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute],
    steps: openExplainTimeline,
    wait: 1400,
  },
  "crew-wake-suppression-timeline": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, wakeWorkerEventsRoute],
    steps: openExplainTimeline,
    wait: 1400,
  },
  // crew-monitoring-delivery: Chief SessionPanel "Monitoring record" with delivered/cleared rows + note.
  "crew-monitoring-delivery": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    steps: [click("button", "Session panel"), scrollTo(1485)],
    wait: 1500,
  },
  // crew-monitoring-context: the same Chief SessionPanel at the Context section (monitoring source row).
  "crew-monitoring-context": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    steps: [click("button", "Session panel"), scrollTo(620)],
    wait: 1500,
  },
  // Round 17: F5 restore-once, W3 crash-loop held state, Z4 claim/Ready details.
  "crew-plan-restored": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    steps: [click("button", "Session panel"), scrollTo(200), hoverRow("Plan restored at 10:42")],
    wait: 1600,
  },
  // F5: the lost -> requested -> restored notice rows (plus verification unknown).
  "crew-plan-restore-notices": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    steps: [click("button", "Session panel"), scrollTo(1690)],
    wait: 1600,
  },
  // F5: Explain Context with the restored-plan source row and Required restored: worker plan.
  "crew-plan-restore-explain": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    steps: [
      click("button", "Session panel"),
      click("button", "Builder · Working", { prefix: true }),
      click("button", "Explain execution", { prefix: true }),
      { do: "scroll", selector: ".crew-explain-panel", top: 300 },
    ],
    wait: 1800,
  },
  // F5: unavailable (no pre-compaction plan snapshot recorded) on t-interrupted, with its notices.
  "crew-plan-restore-unavailable": {
    route: "#/threads/t-interrupted",
    scenario: "crew",
    steps: [click("button", "Session panel"), scrollTo(190), hoverRow("Plan restore unavailable")],
    wait: 1600,
  },
  // W3 crash-loop held state: Recovery with automatic resume paused and manual resume.
  "crew-crash-loop": {
    route: "#/threads/t-interrupted",
    scenario: "crew-crash-loop",
    steps: [click("button", "Session panel"), scrollTo(1400)],
    wait: 1600,
  },
  // Z4 claim / attempt-ID linkage: trace-replay expanded (Claim row + current + superseded attempt history).
  "crew-claim-linkage": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    steps: [
      click("button", "Session panel"),
      click("button", "Trace replay from the last recorded event", { prefix: true }),
      scrollTo(1260),
    ],
    wait: 1600,
  },
  // Z4 Ready detail completeness: resume-report expanded (Claim: No claim yet, checks, brief, scope, revision).
  "crew-ready-detail": {
    route: "#/threads/t-done",
    scenario: "crew-goals",
    steps: [
      click("button", "Session panel"),
      click("button", "Report the resume behaviour", { prefix: true }),
      scrollTo(1180),
    ],
    wait: 1600,
  },
  // Round 18: held queued prompt while the task needs a person (guidance, no Resume) + normal contrast.
  "crew-held-prompt": {
    route: "#/threads/t-interrupted",
    scenario: "crew-crash-loop",
    steps: [],
    wait: 1600,
  },
  "crew-held-prompt-resumed": {
    route: "#/threads/t-interrupted",
    scenario: "crew",
    steps: [],
    wait: 1600,
  },
  // Round 20 / Plan E: K5-a skill inventory, K7-a attempt compare, K3-a selection basis (scenario crew-plan-e).
  "crew-skill-inventory": {
    route: "#/threads/t-done",
    scenario: "crew-plan-e",
    steps: [click("button", "Session panel"), click("button", "Skill library changed", { prefix: true })],
    wait: 1600,
  },
  "crew-skill-inventory-explain": {
    route: "#/threads/t-done",
    scenario: "crew-plan-e",
    steps: [
      click("button", "Session panel"),
      click("button", "Builder · Working", { prefix: true }),
      click("button", "Explain execution", { prefix: true }),
      click("button", "Skill library changed", { prefix: true }),
    ],
    wait: 1800,
  },
  "crew-skill-inventory-narrow": {
    route: "#/threads/t-done",
    scenario: "crew-plan-e",
    width: 420,
    steps: [click("button", "Session panel"), click("button", "Skill library changed", { prefix: true })],
    wait: 1600,
  },
  "crew-explain-attempts": {
    route: "#/threads/t-done",
    scenario: "crew-plan-e",
    steps: [
      click("button", "Session panel"),
      click("button", "Builder · Working", { prefix: true }),
      click("button", "Explain execution", { prefix: true }),
      { do: "scroll", selector: ".crew-explain-panel", top: 260 },
    ],
    wait: 1800,
  },
  "crew-explain-attempt-empty": {
    route: "#/threads/t-approval",
    scenario: "crew-plan-e",
    steps: [
      click("button", "Session panel"),
      click("button", "Builder · Working", { prefix: true }),
      click("button", "Explain execution", { prefix: true }),
    ],
    wait: 1800,
  },
  "crew-explain-selection-basis": {
    route: "#/threads/t-done",
    scenario: "crew-plan-e",
    steps: [
      click("button", "Session panel"),
      click("button", "Builder · Working", { prefix: true }),
      click("button", "Explain execution", { prefix: true }),
      { do: "scroll", selector: ".crew-explain-panel", top: 1640 },
    ],
    wait: 1800,
  },
  // Round 21 / Pass 630: K9-a Restore context (scenario crew-restore-context*).
  "crew-restore-context": {
    route: "#/threads/t-done",
    scenario: "crew-restore-context",
    steps: [click("button", "Session panel"), click("button", "Restore context…")],
    wait: 1800,
  },
  "crew-restore-context-narrow": {
    route: "#/threads/t-done",
    scenario: "crew-restore-context",
    width: 420,
    steps: [click("button", "Session panel"), click("button", "Restore context…")],
    wait: 1800,
  },
  "crew-restore-context-selected": {
    route: "#/threads/t-done",
    scenario: "crew-restore-context",
    steps: [
      click("button", "Session panel"),
      click("button", "Restore context…"),
      click("checkbox", "Select User message message:m-restore-user"),
      click("checkbox", "Select Assistant message message:m-restore-assistant-1"),
      click("checkbox", "Select Compaction summary compaction:42"),
      click("checkbox", "Select Tool result tool:call-1"),
      click("checkbox", "Select Tool result tool:call-2"),
      { do: "scroll", selector: ".crew-restore-dialog .dialog-body", top: 0 },
    ],
    wait: 1800,
  },
  "crew-restore-context-pending": {
    route: "#/threads/t-done",
    scenario: "crew-restore-context-pending",
    steps: [click("button", "Session panel"), click("button", "Restore context…")],
    wait: 1800,
  },
  "crew-restore-context-applied": {
    route: "#/threads/t-done",
    scenario: "crew-restore-context-applied",
    steps: [click("button", "Session panel"), click("button", "Restore context…")],
    wait: 1800,
  },
  "crew-restore-context-cancelled": {
    route: "#/threads/t-done",
    scenario: "crew-restore-context-pending",
    steps: [click("button", "Session panel"), click("button", "Restore context…"), click("button", "Cancel selection")],
    wait: 1800,
  },
  "crew-restore-context-unavailable": {
    route: "#/threads/t-done",
    scenario: "crew-restore-context-unavailable",
    steps: [click("button", "Session panel"), click("button", "Restore context…")],
    wait: 1800,
  },
  "crew-restore-context-superseded": {
    route: "#/threads/t-done",
    scenario: "crew-restore-context-superseded",
    steps: [click("button", "Session panel"), click("button", "Restore context…")],
    wait: 1800,
  },
  "crew-explain-restored": {
    route: "#/threads/t-done",
    scenario: "crew-restore-context-applied",
    steps: [
      click("button", "Session panel"),
      click("button", "Builder · Working", { prefix: true }),
      click("button", "Explain execution", { prefix: true }),
    ],
    wait: 1800,
  },
  // Round 24 / G11: structural delegated-work/completion status (scenario crew-g11*).
  "crew-g11-reply-open": {
    route: "#/threads/t-done",
    scenario: "crew-g11",
    steps: [{ do: "scroll", selector: ".transcript", top: 9999 }],
    wait: 1800,
  },
  "crew-g11-reply-complete": {
    route: "#/threads/t-done",
    scenario: "crew-g11-complete",
    steps: [{ do: "scroll", selector: ".transcript", top: 9999 }],
    wait: 1800,
  },
  "crew-g11-reply-open-narrow": {
    route: "#/threads/t-done",
    scenario: "crew-g11",
    width: 420,
    steps: [{ do: "scroll", selector: ".transcript", top: 9999 }],
    wait: 1800,
  },
  "crew-g11-session-open": {
    route: "#/threads/t-done",
    scenario: "crew-g11",
    steps: [click("button", "Session panel")],
    wait: 1600,
  },
  "crew-g11-session-complete": {
    route: "#/threads/t-done",
    scenario: "crew-g11-complete",
    steps: [click("button", "Session panel")],
    wait: 1600,
  },
  "crew-g11-no-delegated": {
    route: "#/threads/t-done",
    scenario: "crew-g11-none",
    steps: [click("button", "Session panel")],
    wait: 1600,
  },
  "crew-g11-unknown": {
    route: "#/threads/t-done",
    scenario: "crew-g11-unknown",
    steps: [click("button", "Session panel")],
    wait: 1600,
  },
  "crew-g11-session-queued-jobs": {
    route: "#/threads/t-done",
    scenario: "crew-g11-queued-jobs",
    steps: [click("button", "Session panel")],
    wait: 1600,
  },
  "crew-g11-waiting": {
    route: "#/threads/t-done",
    scenario: "crew-g11-waiting",
    steps: [{ do: "scroll", selector: ".transcript", top: 9999 }],
    wait: 1800,
  },
  // Round 25: plugins overview request fails (GET /api/plugins 500 with the service message).
  "plugins-hub-error": {
    route: "#/plugins",
    scenario: "plugins-overview-error",
    wait: 1800,
  },
  "plugins-detail-error": {
    route: "#/plugins/snap_shot",
    scenario: "plugins-overview-error",
    wait: 1800,
  },
  // Round 26: G11 Phase 2 dedicated delegated_work Explain row (W5 context source).
  "crew-explain-delegated-work": {
    route: "#/threads/t-approval",
    scenario: "crew-explain-delegated-work",
    steps: [click("button", "Session panel"), click("button", "Builder", { prefix: true, within: "Workers" }), click("button", "Explain execution", { prefix: true })],
    wait: 1800,
  },
};
