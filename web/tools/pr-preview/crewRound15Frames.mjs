// DEVELOPMENT ONLY. Round-15 Crew preview frames: trusted Code Mode tool groups, checkpoint
// request/ack state, and the background job live log tail. Fixtures are invented for the frames.
import { crewSessionFixtures } from "./crewSessionFrames.mjs";

const { sessionFixture, botsRoute, workerThreadRoute, workerEvents, workerEventsRoute, sessionRoute, openBotPane, click } = crewSessionFixtures;

const at = (hour, minute) => new Date(2026, 11, 16, hour, minute, 0).toISOString();

// --- background job log: GET /api/crew/threads/{id}/jobs/{job_id}/log?cursor=...
// Two replies: the 64 KiB tail (truncated) then a cheap unchanged poll, so the frame stays "tailing".
const jobLogRoute = {
  route: "**/api/crew/threads/t-approval/jobs/job-k2/log*",
  replies: [
    {
      text: "RUN  v3.2.1  /repo/atlas-wt/build\n ✓ keyboard fixture  (12 ms)\n ✓ register tests  (44 ms)\n › running 3 of 5 checks…\n",
      next_cursor: 420, truncated: true, ended: false, available: true,
    },
    { text: "", next_cursor: 420, truncated: false, ended: false, available: true },
  ],
};
const jobLogEndedRoute = {
  route: "**/api/crew/threads/t-approval/jobs/job-k2/log*",
  replies: [{
    text: "RUN  v3.2.1  /repo/atlas-wt/build\n ✓ keyboard fixture  (12 ms)\n ✓ register tests  (44 ms)\n ✓ dialog focus trap  (31 ms)\n ✓ Escape returns focus  (26 ms)\n ✓ narrow layout  (18 ms)\n\n5 passed (5) · 131 ms\n",
    next_cursor: 512, truncated: false, ended: true, available: true,
  }],
};
const jobLogUnavailableRoute = {
  route: "**/api/crew/threads/t-approval/jobs/job-k2/log*",
  json: { text: "", next_cursor: 0, truncated: false, ended: false, available: false },
};

// --- checkpoint request/ack: compact session view so the worker rows, hovered detail and both
// notice rows fit the 760 px frame.
const requestedCheckpoint = {
  state: "requested", requested_at: at(10, 56), episode: "possible_stall",
  note: "Share what changed so far; no need to stop.",
};
const acknowledgedCheckpoint = {
  state: "acknowledged", requested_at: at(10, 50), episode: "stuck_quiet",
  acknowledged_at: at(11, 2), acknowledged_by: "progress",
};
const checkpointSession = {
  ...sessionFixture,
  environment: {
    project_name: "Atlas", trusted: true, branch: "main", baseline_head: "e421c7abcdef0123456789",
    goal_state: "active", execution_host: "local_service", execution_host_os: "macos",
    runtime_engine: "claude", runtime_name: "Claude Code", runtime_version: "2.1.0", runtime_tier: "native", runtime_installed: true,
    profile_kind: "native",
  },
  questions: undefined,
  context: null,
  deliverables: [],
  workers: [
    { ...sessionFixture.workers[1], checkpoint: requestedCheckpoint },
    { ...sessionFixture.workers[0], checkpoint: acknowledgedCheckpoint },
  ],
  shared_tasks: [],
  background_jobs: [],
  notices: [
    {
      code: "checkpoint_requested", tone: "warning",
      reason: "Checkpoint requested; no answer yet. Work continues and was not cancelled.",
      task_id: "T-controls", attempt_id: "T-controls", bot_id: "build", worker_thread_id: "w-build",
      checkpoint: requestedCheckpoint,
    },
    {
      code: "checkpoint_acknowledged", tone: "neutral",
      reason: "Checkpoint acknowledged. Work continues.",
      task_id: "T-keyboard", attempt_id: "T-keyboard", bot_id: "review", worker_thread_id: "w-review",
      checkpoint: acknowledgedCheckpoint,
    },
  ],
};
const checkpointSessionRoute = { route: "**/api/crew/threads/t-approval/session", json: checkpointSession };
const checkpointBotsRoute = botsRoute;

// --- trusted Code Mode tool groups: W2's GET /api/crew/threads/{id}/tool-groups.
const toolGroupEvents = [
  ...workerEvents,
  ...(() => {
    const run = (seq, event) => ({
      seq, thread_id: "w-build", run_id: "run-1", ts: new Date(2026, 11, 16, 10, 6, seq).toISOString(), event,
    });
    return [
      run(38, { type: "TOOL_CALL_START", toolCallId: "tc-code", toolCallName: "mcp__orbyn_engineering__orbyn_code_run" }),
      run(39, { type: "TOOL_CALL_ARGS", toolCallId: "tc-code", delta: JSON.stringify({ code: "const list = await tools.orbyn_thread_list({}); return list;" }) }),
      run(40, { type: "TOOL_CALL_END", toolCallId: "tc-code" }),
      run(41, { type: "TOOL_CALL_RESULT", messageId: "tr-code", toolCallId: "tc-code", content: JSON.stringify({ runId: "run_7c41e2", result: "ok" }), role: "tool" }),
    ];
  })(),
];
const toolGroupEventsRoute = { route: "**/api/threads/w-build/events*", events: toolGroupEvents };
const toolGroupsRoute = {
  route: "**/api/crew/threads/w-build/tool-groups",
  json: {
    thread_id: "w-build",
    groups: [{
      parent_tool_call_id: "tc-code",
      parent_tool_name: "mcp__orbyn_engineering__orbyn_code_run",
      parent_description: "Code Mode run",
      run_id: "run_7c41e2",
      trusted: true,
      child_count: 3,
      children: [
        { tool_call_id: "code-run:run_7c41e2:1", index: 1, tool: "orbyn_thread_list", status: "ok", duration_ms: 12 },
        { tool_call_id: "code-run:run_7c41e2:2", index: 2, tool: "orbyn_thread_read", status: "failed", duration_ms: 1840 },
        { tool_call_id: "code-run:run_7c41e2:3", index: 3, tool: "orbyn_thread_update", status: "denied", duration_ms: 4 },
      ],
    }],
  },
};

const logSteps = [
  click("button", "Session panel"),
  click("button", "Log", { within: "Background jobs" }),
];

export const crewRound15Frames = {
  // crew-tool-groups: Explain → Tool calls with W2's trusted Code Mode parent and nested run calls.
  "crew-tool-groups": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, toolGroupEventsRoute, toolGroupsRoute],
    steps: [...openBotPane, click("button", "Explain execution", { prefix: true }), click("tab", "Tool calls")],
    wait: 1600,
  },
  // crew-checkpoint-request: requested worker row hovered for its detail/note, beside the acknowledged row.
  "crew-checkpoint-request": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [checkpointSessionRoute, checkpointBotsRoute, workerThreadRoute, { route: "**/api/threads/w-build/events*", events: workerEvents }],
    steps: [
      click("button", "Session panel"),
      { do: "scroll", selector: ".crew-sp-scroll", top: 160 },
      { do: "hover", selector: ".crew-sp-rows[aria-label='Workers'] button", text: "Checkpoint requested" },
    ],
    wait: 1400,
  },
  // crew-checkpoint-notices: both checkpoint notice rows (requested + acknowledged) without the hover card.
  "crew-checkpoint-notices": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [checkpointSessionRoute, checkpointBotsRoute, workerThreadRoute, { route: "**/api/threads/w-build/events*", events: workerEvents }],
    steps: [click("button", "Session panel"), { do: "scroll", selector: ".crew-sp-scroll", top: 230 }],
    wait: 1400,
  },
  // crew-job-log: Background jobs → Log on the first running job; tailing with skipped/truncated note.
  "crew-job-log": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute, jobLogRoute],
    steps: [...logSteps],
    wait: 1700,
  },
  // crew-job-log-ended: the recorded job log reached its end; no more lines will arrive.
  "crew-job-log-ended": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute, jobLogEndedRoute],
    steps: [...logSteps],
    wait: 1400,
  },
  // crew-job-log-unavailable: the service recorded no readable log for this job.
  "crew-job-log-unavailable": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [sessionRoute, botsRoute, workerThreadRoute, workerEventsRoute, jobLogUnavailableRoute],
    steps: [...logSteps],
    wait: 1400,
  },
};
