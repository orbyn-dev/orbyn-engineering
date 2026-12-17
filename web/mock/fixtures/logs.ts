/** mock-fixture: deterministic thread event logs and scripted replies. Never shipped. */
import type { AgUiEvent, Approval, JsonValue, WireThreadEvent } from "../../src/api/types.ts";
import { iso, lifecycle } from "./core.ts";
import { baseThread, pendingApprovals } from "./threads.ts";

let seqCounter = 0;
const logOf = (threadId: string, runId: string, offset: number, events: AgUiEvent[]) =>
  events.map((event, at): WireThreadEvent => ({
    seq: 0,
    thread_id: threadId,
    run_id: runId,
    ts: iso(offset + at * 2),
    event: event,
  }));

export function sequence(events: WireThreadEvent[]): WireThreadEvent[] {
  seqCounter = 0;
  return events.map((event) => ({ ...event, seq: ++seqCounter }));
}

export const user = (id: string, text: string): AgUiEvent[] => [
  { type: "TEXT_MESSAGE_START", messageId: id, role: "user" },
  { type: "TEXT_MESSAGE_CONTENT", messageId: id, delta: text },
  { type: "TEXT_MESSAGE_END", messageId: id },
];

export const assistant = (id: string, text: string): AgUiEvent[] => [
  { type: "TEXT_MESSAGE_START", messageId: id, role: "assistant" },
  { type: "TEXT_MESSAGE_CONTENT", messageId: id, delta: text },
  { type: "TEXT_MESSAGE_END", messageId: id },
];

export const reasoning = (id: string, text: string): AgUiEvent[] => [
  { type: "REASONING_MESSAGE_START", messageId: id, role: "assistant" },
  { type: "REASONING_MESSAGE_CONTENT", messageId: id, delta: text },
  { type: "REASONING_MESSAGE_END", messageId: id },
];

const tool = (id: string, name: string, args: string, result: string): AgUiEvent[] => [
  { type: "TOOL_CALL_START", toolCallId: id, toolCallName: name },
  { type: "TOOL_CALL_ARGS", toolCallId: id, delta: args },
  { type: "TOOL_CALL_END", toolCallId: id },
  { type: "TOOL_CALL_RESULT", messageId: `${id}-r`, toolCallId: id, content: result, role: "tool" },
];

/** The outcome the driver reports for a call that has no exit code: a read, an edit, a fetch. */
const succeeded = (id: string): AgUiEvent => ({ type: "CUSTOM", name: "tool.outcome", value: { toolCallId: id, outcome: "success" } });

/** A call the engine started and ended without ever answering it. */
const unanswered = (id: string, name: string, args: string): AgUiEvent[] => [
  { type: "TOOL_CALL_START", toolCallId: id, toolCallName: name },
  { type: "TOOL_CALL_ARGS", toolCallId: id, delta: args },
  { type: "TOOL_CALL_END", toolCallId: id },
];

/** The exit code the driver reports once a command ends. */
const exited = (id: string, exitCode: number): AgUiEvent => ({ type: "CUSTOM", name: "tool.finished", value: { toolCallId: id, exitCode } });

const hundredLines = Array.from({ length: 214 }, (_, at) => `  ✓ e2e/case-${String(at + 1).padStart(2, "0")}.spec.ts ${40 + (at % 9) * 7}ms`).join("\n");

const approvalSnapshot = (approval: Approval): AgUiEvent => ({
  type: "ACTIVITY_SNAPSHOT",
  messageId: `approval-${approval.id}`,
  activityType: "approval",
  content: approval as unknown as JsonValue,
  replace: true,
});

export const approvalEvent = approvalSnapshot;

const longAnswer = `The log is the source of truth. Every run event is stored in \`thread_events\` first, then broadcast, so delivery to a client is only a projection.

## How a client resumes

1. The client keeps the highest \`seq\` it has applied.
2. On reconnect it sends that value as \`Last-Event-ID\`.
3. The service replays everything after it, then follows live.

Nothing is lost, because a live subscriber is added **before** the replay query runs. Duplicates are possible at that seam, which is why the client drops a \`seq\` it has already seen.

\`\`\`rust
// Replay first, then follow live, so a reconnecting client misses nothing.
let mut live = bus.subscribe(thread_id);
let replay = store.events_after(thread_id, last_seq)?;
for event in replay.into_iter().chain(live.dedupe_after(last_seq)) {
    sink.send(event).await?;
}
\`\`\`

| Case | Result |
| --- | --- |
| Tab sleeps for an hour | Full replay from the last seq |
| Service restarts mid-run | Run becomes \`interrupted\`, stream replays to the end |
| Same event twice | Second copy is dropped by \`seq\` |

> A snapshot is not an event barrier. Only \`seq\` orders the log.

See [the AG-UI event spec](https://docs.ag-ui.com/concepts/events) for the event names. A very long path to check wrapping: \`crates/orbyn-core/src/runs/owner/fencing/compare_and_set_previous_state_transition.rs\`.
`;

const longToolOutput = Array.from(
  { length: 60 },
  (_, at) => `test approvals::tests::case_${String(at).padStart(3, "0")}_expires_open_approvals_when_the_driver_exits ... ok`,
).join("\n");

/** The imported history as ordinary log events, with no tool calls or reasoning. */
export function importedLog(): WireThreadEvent[] {
  return sequence([
    ...logOf("t-imported", "r-imported", -240, [
      { type: "RUN_STARTED", threadId: "t-imported", runId: "r-imported" },
      ...user("u1", "The logout page redirects back to itself in a loop."),
      ...assistant("a1", "The cookie is cleared after the redirect has already fired, so the next request still looks signed in. I would clear it first."),
      ...user("u2", "Do that, then check the sign-in page does the same."),
      ...assistant("a2", "Done: the cookie is cleared before the redirect, and the sign-in page already did it in that order."),
      { type: "RUN_FINISHED", threadId: "t-imported", runId: "r-imported", outcome: { type: "success" } },
    ]),
  ]);
}

export function invoiceWorkers() {
  return [
    { id: "dates", title: "Review date validation", result: "Reviewed date validation." },
    { id: "fixture", title: "Review CSV fixture", result: "CSV fixture mismatch." },
  ].map(({ id, title, result }) => {
    const threadId = `t-invoice-${id}`;
    const runId = `r-invoice-${id}`;
    const thread = baseThread(threadId, "p-app", title, "claude", -100, {
      lifecycle: { ...lifecycle(), parent_thread_id: "t-done", relation: "subagent" },
      last_run_state: "completed",
    });
    const events = sequence(logOf(threadId, runId, -118, [
      { type: "RUN_STARTED", threadId, runId },
      ...user("request", title), ...assistant("review", result),
      { type: "RUN_FINISHED", threadId, runId, outcome: { type: "success" } },
    ]));
    return { thread, events };
  });
}

/** A pair of unsuccessful edits with separate event IDs. A finished turn need not mean a successful edit. */
export function invoiceLog(withReceipt = false): WireThreadEvent[] {
  const stamp = { plan_id: "plan-t-done-1", revision: 2, constraints_masked: true };
  const receipts: AgUiEvent[] = withReceipt ? [
    { type: "CUSTOM", name: "session_plan.prepared", value: { ...stamp, attempt: 1 } },
    { type: "CUSTOM", name: "session_plan.prepared", value: { ...stamp, attempt: 2 } },
    { type: "CUSTOM", name: "session_plan.included", value: { ...stamp, attempt: 2 } },
  ] : [];
  const edit = (id: string, reason: string): AgUiEvent[] => [
    ...tool(id, "Edit", JSON.stringify({ file_path: "invoices.csv", old_string: "12/07", new_string: "2026-07-12" }), reason),
    { type: "CUSTOM", name: "tool.outcome", value: { toolCallId: id, outcome: "failure" } },
  ];
  return sequence([
    ...logOf("t-done", "r-done", -16388, [
      { type: "RUN_STARTED", threadId: "t-done", runId: "r-done" },
      ...user("request", "Check the invoice dates and verify the exported CSV."),
      ...receipts,
      ...tool("read", "Read", '{"file_path":"invoices.csv"}', "invoice,date,total"), succeeded("read"),
      ...tool("check", "Bash", '{"command":"npm test -- invoices"}', "Invoice export checks passed."), exited("check", 0),
    ]),
    ...logOf("t-done", "r-done", -132, [
      { type: "CUSTOM", name: "skill.loaded", value: {
        skill_id: "invoice-export", source: "library", digest: "7a".repeat(32),
        library_revision: "a41c9e2c0ffee0123456789abcdef0123456789a",
      } },
      ...edit("date-1", "The selected date occurs twice."),
      ...edit("date-2", "The export changed after the file was read."),
      ...assistant("report", "Two edits failed. Review the invoice dates before changing the export."),
      { type: "RUN_FINISHED", threadId: "t-done", runId: "r-done", outcome: { type: "success" } },
    ]),
  ]);
}

/** Round-27 G13 fallback sample: a valid engine.warning in the invoice turn, or a malformed one. */
export function fallbackWarningLog(malformed = false): WireThreadEvent[] {
  const base = invoiceLog();
  const last = base.pop();
  if (!last) return base;
  const message = malformed ? "" : "retired-model is not available, so this turn runs on fallback-model.";
  return sequence([
    ...base,
    {
      seq: 0, thread_id: "t-done", run_id: "r-done", ts: iso(-90),
      event: { type: "CUSTOM", name: "engine.warning", value: { message } },
    },
    last,
  ]);
}

/** One mention, one repeated Library receipt, then distinct Device loads in a later turn. */
export function invoiceSkillsLog(): WireThreadEvent[] {
  const receipt = (skill_id: string, source: "library" | "device"): AgUiEvent => ({
    type: "CUSTOM", name: "skill.loaded", value: {
      skill_id, source, digest: (source === "library" ? "7a" : "8b").repeat(32),
      library_revision: source === "library" ? "a41c9e2c0ffee0123456789abcdef0123456789a" : null,
    },
  });
  const turn = (runId: string, start: number, request: string, loads: AgUiEvent[], report: string) =>
    logOf("t-done", runId, start, [
      { type: "RUN_STARTED", threadId: "t-done", runId },
      ...user(runId + "-request", request),
      ...loads,
      ...assistant(runId + "-reply", report),
      { type: "RUN_FINISHED", threadId: "t-done", runId, outcome: { type: "success" } },
    ]);
  return sequence([
    ...turn("r-mention", -350, "What does invoice-export cover?", [], "It covers invoice dates and CSV output."),
    ...turn("r-export", -240, "Check the invoice dates and verify the exported CSV.",
      [receipt("invoice-export", "library"), receipt("invoice-export", "library")],
      "The export contains two dates that need review."),
    ...turn("r-done", -120, "Compare the local checks.",
      [receipt("invoice-export", "device"), receipt("csv-review", "device")],
      "Both local checks flagged the date format."),
  ]);
}

/** Isolate the long Activity preview from the small session, receipt and Crew fixtures. */
export function invoiceOutcomeLog() {
  const at = (seconds: number, events: AgUiEvent[]) => logOf("t-done", seconds >= 16230 ? "r-check" : "r-done", 0, events)
    .map((event, i) => ({ ...event, ts: new Date(Date.UTC(2026, 11, 13, 9, 0, seconds + 2 * i)).toISOString() }));
  const failed = (id: string, reason: string): AgUiEvent[] => [
    ...tool(id, "Edit", '{"file_path":"invoices.csv"}', reason),
    { type: "CUSTOM", name: "tool.outcome", value: { toolCallId: id, outcome: "failure" } },
  ];
  return sequence([
    ...at(-8, [{ type: "RUN_STARTED", threadId: "t-done", runId: "r-done" },
      ...user("request", "Check the invoice dates and verify the exported CSV.")]),
    ...Array.from({ length: 529 }, (_, index) => {
      const id = `check-${index}`;
      return at(index * 30, [...tool(id, "Bash", '{"command":"npm test -- invoices"}', "Done"), exited(id, 0)]);
    }).flat(),
    ...at(16080, failed("dates-1", "The selected date occurs twice.")),
    ...at(16140, failed("dates-2", "The export changed after the file was read.")),
    ...at(16220, [{ type: "RUN_FINISHED", threadId: "t-done", runId: "r-done", outcome: { type: "success" } }]),
    ...at(16230, [{ type: "RUN_STARTED", threadId: "t-done", runId: "r-check" },
      ...user("verify", "Inspect the invoice file again.")]),
    ...["first", "second", "third"].flatMap((id, i) => at(16240 + i * 10, [
      ...tool(id, "Read", '{"path":"invoices.csv"}', "invoice,date,total"), succeeded(id),
    ])),
    ...at(16270, [...assistant("report", "Two edits failed. Review the invoice dates before changing the export."),
      { type: "RUN_FINISHED", threadId: "t-done", runId: "r-check", outcome: { type: "success" } }]),
  ]);
}

export function logs(): Record<string, WireThreadEvent[]> {
  const pending = pendingApprovals();
  const [ap1, ap2, ap3] = pending as [Approval, Approval, Approval];
  return {
    "t-approval": sequence(
      logOf("t-approval", "r-approval", -360, [
        { type: "RUN_STARTED", threadId: "t-approval", runId: "r-approval" },
        ...user("u1", "When the driver exits with an approval still open, the engine hangs. Expire it and send a denial."),
        ...reasoning("rs1", "The approval lifecycle says driver exit expires open approvals and the engine receives a denial. I should find where the driver exit is observed, then check whether the compare-and-set covers a late decision."),
        ...tool("c1", "Read", '{"path":"crates/orbyn-core/src/run_owner.rs"}', "pub struct RunOwner {\n    run_id: RunId,\n    epoch: OwnerEpoch,\n    ...\n}"),
        ...tool("c2", "Grep", '{"pattern":"expire_open","path":"crates/orbyn-core/src"}', "crates/orbyn-core/src/approvals.rs:88: pub fn expire_open(&self, run: RunId)"),
        {
          type: "ACTIVITY_SNAPSHOT",
          messageId: "plan-1",
          activityType: "plan",
          content: { steps: [
            { title: "Find where driver exit is observed", status: "completed" },
            { title: "Expire open approvals on exit", status: "in_progress" },
            { title: "Send the denial to the engine", status: "pending" },
            { title: "Add a regression test", status: "pending" },
          ] },
          replace: true,
        },
        ...assistant("a1", "`expire_open` exists but is only called on cancel. I'll call it from the exit path and add a test. I need to run the tests and edit two files."),
        {
          type: "ACTIVITY_SNAPSHOT",
          messageId: "diff-1",
          activityType: "diff",
          content: { files: [
            { path: "crates/orbyn-core/src/approvals.rs", additions: 14, deletions: 2 },
            { path: "crates/orbyn-core/src/run_owner.rs", additions: 6, deletions: 1 },
          ] },
          replace: true,
        },
        approvalSnapshot(ap1),
        approvalSnapshot(ap2),
      ]),
    ),
    "t-site-approval": sequence(
      logOf("t-site-approval", "r-site", -640, [
        { type: "RUN_STARTED", threadId: "t-site-approval", runId: "r-site" },
        ...user("u1", "Deploy a preview of the pricing page."),
        ...assistant("a1", "The build passed. Publishing the preview needs your approval."),
        approvalSnapshot(ap3),
      ]),
    ),
    "t-done": sequence([
      ...logOf("t-done", "r-done", -1900, [
        { type: "RUN_STARTED", threadId: "t-done", runId: "r-done" },
        ...user("u1", "Explain how the event log resumes after a reconnect. Include the edge cases."),
        ...reasoning("rs1", "I should read the architecture document first, then the store query."),
        ...tool("c1", "Read", '{"path":"docs/architecture.md"}', "## Event stream\n\nEvery run event is stored in `thread_events` with a per-thread `seq`, then broadcast."),
        ...tool("c2", "Bash", '{"command":"cargo test -p orbyn-core events"}', longToolOutput),
        ...assistant("a1", longAnswer),
        { type: "RUN_FINISHED", threadId: "t-done", runId: "r-done", outcome: { type: "success" } },
      ]),
    ]),
    "t-tools": sequence([
      ...logOf("t-tools", "r-tools", -1800, [
        { type: "RUN_STARTED", threadId: "t-tools", runId: "r-tools" },
        ...user("u1", "Run the tests and check the redirect still works."),
        ...tool("c1", "Bash", '{"command":"git status --short"}', " M auth/redirect.ts\n M auth/redirect.test.ts\n?? auth/next.ts"),
        exited("c1", 0),
        ...tool("c2", "Bash", JSON.stringify({ command: 'rg -n "next" auth/redirect.ts auth/session.ts' }), "auth/redirect.ts:13:  const next = req.query.next"),
        exited("c2", 0),
        ...tool("c3", "Bash", '{"command":"npm test -- --reporter=dot"}', " ✓ auth/redirect.test.ts (6)\n ✗ e2e/login.spec.ts › returns to the page after sign-in\n   AssertionError: expected \"/home\" to equal \"/settings\"\n\n Tests  1 failed | 47 passed (48)"),
        exited("c3", 1),
        ...tool("c4", "Read", '{"file_path":"/Users/dev/code/orbyn-engineering-app/auth/redirect.ts","offset":12,"limit":7}', "    12→export function after(req) {\n    13→  const next = req.query.next\n    14→  if (!next) return \"/\"\n    15→  const url = new URL(next, req.origin)\n    16→  if (url.host !== req.host) return \"/\"\n    17→  return url.pathname + url.search\n    18→}"),
        succeeded("c4"),
        ...tool("c5", "Read", '{"file_path":"/Users/dev/code/orbyn-engineering-app/auth/session.ts"}', "     1→export const session = {}"),
        succeeded("c5"),
        ...tool("c6", "Edit", JSON.stringify({ file_path: "/Users/dev/code/orbyn-engineering-app/auth/redirect.ts", old_string: '  return "/home"', new_string: '  const next = req.query.next\n  return inside(next) ? next : "/"' }), "The file has been updated."),
        succeeded("c6"),
        ...tool("c7", "Write", JSON.stringify({ file_path: "/Users/dev/code/orbyn-engineering-app/auth/next.ts", content: 'export function inside(next) {\n  if (!next) return false\n  return !next.startsWith("//")\n}' }), "File created successfully at: /Users/dev/code/orbyn-engineering-app/auth/next.ts"),
        succeeded("c7"),
        ...tool("c8", "Grep", '{"pattern":"AGENTS.md"}', "AGENTS.md:1:# Orbyn Engineering library instructions\nCLAUDE.md:3:@AGENTS.md\ndocs/agents/roles.md:14:Read AGENTS.md before you edit"),
        succeeded("c8"),
        ...tool("c9", "LS", '{"path":"/Users/dev/code/orbyn-engineering-app/auth"}', "- /Users/dev/code/orbyn-engineering-app/auth/\n  - redirect.ts\n  - redirect.test.ts\n  - session.ts"),
        succeeded("c9"),
        ...tool("c10", "WebFetch", '{"url":"https://cheatsheetseries.owasp.org/cheatsheets/Unvalidated_Redirects_and_Forwards_Cheat_Sheet.html"}', "Redirects and forwards are common. Check the destination against an allowlist."),
        succeeded("c10"),
        ...tool("c11", "mcp__orbyn-memory__find", '{"query":"login redirect","scope":"project","limit":5}', "Redirects must stay on the app's own host"),
        succeeded("c11"),
        ...tool("c12", "Bash", '{"command":"python3 -m unittest discover -s tests -v"}', hundredLines),
        exited("c12", 0),
        ...tool("c13", "Bash", '{"command":"git diff --exit-code auth/"}', ""),
        exited("c13", 0),
        ...assistant("a1", "The redirect ignored `next`. I changed it and the tests now expect the original page."),
        { type: "RUN_FINISHED", threadId: "t-tools", runId: "r-tools", outcome: { type: "success" } },
      ]),
    ]),
    "t-summary-work": sequence([
      ...logOf("t-summary-work", "r-summary-work", -1600, [
        { type: "RUN_STARTED", threadId: "t-summary-work", runId: "r-summary-work" },
        ...user("u1", "Run the tests, fix what fails and check the docs link."),
        ...tool("s1", "Read", '{"file_path":"/Users/dev/code/orbyn-engineering-app/auth/redirect.ts"}', "export function after(req) {}"),
        succeeded("s1"),
        ...tool("s2", "Read", '{"file_path":"/Users/dev/code/orbyn-engineering-app/auth/session.ts"}', "export const session = {}"),
        succeeded("s2"),
        ...tool("s3", "Read", '{"file_path":"/Users/dev/code/orbyn-engineering-app/auth/next.ts"}', "export function inside(next) {}"),
        succeeded("s3"),
        ...tool("s4", "Edit", JSON.stringify({ file_path: "/Users/dev/code/orbyn-engineering-app/auth/redirect.ts", old_string: "a", new_string: "b" }), "The file has been updated."),
        succeeded("s4"),
        ...tool("s5", "Edit", JSON.stringify({ file_path: "/Users/dev/code/orbyn-engineering-app/auth/next.ts", old_string: "a", new_string: "b" }), "The file has been updated."),
        succeeded("s5"),
        ...["npm test auth", "npm run lint", "npm run typecheck", "git diff --stat", "npm run build"].flatMap((command, at) => [
          ...tool(`s${6 + at}`, "Bash", JSON.stringify({ command }), at === 1 ? "2 problems (1 error)" : "ok"),
          exited(`s${6 + at}`, at === 1 ? 1 : 0),
        ]),
        ...["redirect", "next", "session"].flatMap((pattern, at) => [
          ...tool(`s${11 + at}`, "Grep", JSON.stringify({ pattern }), "auth/redirect.ts:13"),
          succeeded(`s${11 + at}`),
        ]),
        ...tool("s14", "WebFetch", '{"url":"https://docs.example.com/redirects"}', "Redirects and forwards"),
        succeeded("s14"),
        ...unanswered("s15", "WebFetch", '{"url":"https://docs.example.com/login"}'),
        ...assistant("a1", "The failing test is fixed. I could not confirm the docs link: the page fetch returned no result."),
        { type: "RUN_FINISHED", threadId: "t-summary-work", runId: "r-summary-work", outcome: { type: "success" } },
      ]),
    ]),
    "t-summary-outcomes": sequence([
      ...logOf("t-summary-outcomes", "r-summary-outcomes", -1500, [
        { type: "RUN_STARTED", threadId: "t-summary-outcomes", runId: "r-summary-outcomes" },
        ...user("u1", "Run the tests, the linter and the build."),
        ...tool("o1", "Bash", '{"command":"npm test auth"}', "ok"),
        exited("o1", 0),
        ...tool("o2", "Bash", '{"command":"npm run lint"}', "2 problems (1 error)"),
        exited("o2", 1),
        ...unanswered("o3", "Bash", '{"command":"git fetch origin"}'),
        ...tool("o4", "Bash", '{"command":"npm run build"}', "built"),
        ...assistant("a1", "The fetch ended without a result and the build reported no outcome, so the summary counts neither as passed."),
        { type: "RUN_FINISHED", threadId: "t-summary-outcomes", runId: "r-summary-outcomes", outcome: { type: "success" } },
      ]),
    ]),
    "t-tools-live": sequence([
      ...logOf("t-tools-live", "r-tools-live", -130, [
        { type: "RUN_STARTED", threadId: "t-tools-live", runId: "r-tools-live" },
        ...user("u1", "Run the tests."),
        ...tool("l1", "Bash", '{"command":"git status --short"}', " M auth/redirect.ts"),
        exited("l1", 0),
        { type: "TOOL_CALL_START", toolCallId: "l2", toolCallName: "Bash" },
        { type: "TOOL_CALL_ARGS", toolCallId: "l2", delta: '{"command":"python3 -m unittest discover -s tests -v"}' },
        { type: "CUSTOM", name: "tool.output", value: { toolCallId: "l2", delta: "  ✓ e2e/case-01.spec.ts 47ms\n  ✓ e2e/case-02.spec.ts 54ms\n  … e2e/case-03.spec.ts" } },
      ]),
    ]),
    "t-failed": sequence(
      logOf("t-failed", "r-failed", -3700, [
        { type: "RUN_STARTED", threadId: "t-failed", runId: "r-failed" },
        ...user("u1", "Upgrade tokio to the latest release and fix whatever breaks."),
        ...tool("c1", "Bash", '{"command":"cargo update -p tokio"}', "Updating tokio v1.40.0 -> v1.48.0"),
        { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" },
        { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "The update applied. Three call sites use a removed" },
        { type: "RUN_ERROR", message: "Codex exited unexpectedly with status 137.", code: "engine_exit" },
      ]),
    ),
    "t-interrupted": sequence(
      logOf("t-interrupted", "r-int", -5500, [
        { type: "RUN_STARTED", threadId: "t-interrupted", runId: "r-int" },
        ...user("u1", "Backfill the missing audit rows."),
        ...assistant("a1", "Audit rows are append-only, so a backfill has to be new rows that name the gap."),
      ]),
    ),
    "t-unmanaged": sequence(
      logOf("t-unmanaged", "r-un", -7300, [
        { type: "RUN_STARTED", threadId: "t-unmanaged", runId: "r-un" },
        ...user("u1", "Rewrite the hero copy to be shorter."),
        ...assistant("a1", "Done in the terminal session. See the Terminal panel for the output."),
        { type: "RUN_FINISHED", threadId: "t-unmanaged", runId: "r-un", outcome: { type: "success" } },
      ]),
    ),
    "t-run-no-reply": sequence(
      logOf("t-run-no-reply", "r-nr", -610, [
        { type: "RUN_STARTED", threadId: "t-run-no-reply", runId: "r-nr" },
        ...user("u1", "Find out why login sends people back to /home instead of the page they were on."),
        { type: "RUN_ERROR", message: "No reply: the engine finished without answering. Send your message again.", code: "engine_failed" },
      ]),
    ),
    "t-run-session-lost": sequence(
      logOf("t-run-session-lost", "r-sl", -550, [
        { type: "RUN_STARTED", threadId: "t-run-session-lost", runId: "r-sl" },
        ...user("u1", "Find out why login sends people back to /home instead of the page they were on."),
        { type: "RUN_ERROR", message: "The engine lost this conversation.", code: "engine_failed" },
      ]),
    ),
    "t-bg-stopped": sequence(
      logOf("t-bg-stopped", "r-bs", -490, [
        { type: "RUN_STARTED", threadId: "t-bg-stopped", runId: "r-bs" },
        ...user("u1", "Start the dev server, then fix the redirect."),
        ...tool("c1", "Bash", '{"command":"pnpm dev --port 5173"}', "VITE v7 ready on http://localhost:5173"),
        ...assistant("a1", "The redirect now uses next when it points inside the app. I left the dev server and a review running."),
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b1", taskType: "local_bash", description: "pnpm dev --port 5173" } },
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b2", taskType: "local_agent", description: "Review every caller of after() in the auth module for open redirects and report any that pass the next parameter through unchecked" } },
        { type: "RUN_FINISHED", threadId: "t-bg-stopped", runId: "r-bs", outcome: { type: "success" } },
      ]),
    ),
    "t-bg-stopped-many": sequence(
      logOf("t-bg-stopped-many", "r-bm", -430, [
        { type: "RUN_STARTED", threadId: "t-bg-stopped-many", runId: "r-bm" },
        ...user("u1", "Review the redirect, check the tests, and keep the dev server and type checker running."),
        ...assistant("a1", "The redirect is fixed. The review and the other work were still running when I finished."),
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b1", taskType: "local_agent", description: "Review callers of after()" } },
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b2", taskType: "local_agent", description: "Check the login tests for stale redirects" } },
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b3", taskType: "local_bash", description: "pnpm dev --port 5173" } },
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b4", taskType: "local_bash", description: "pnpm typecheck --watch" } },
        { type: "CUSTOM", name: "background.stopped", value: { taskId: "b5", taskType: "monitor" } },
        { type: "RUN_FINISHED", threadId: "t-bg-stopped-many", runId: "r-bm", outcome: { type: "success" } },
      ]),
    ),
  };
}

export const replyEvents = (runId: string, threadId: string, prompt: string, messageId: string): AgUiEvent[] => [
  { type: "RUN_STARTED", threadId, runId },
  ...user(`u-${messageId}`, prompt),
  ...reasoning(`r-${messageId}`, "This mock run replays a fixed script so the interface can be checked without an engine."),
  ...tool(`c-${messageId}`, "Read", '{"path":"README.md"}', "# orbyn-engineering-app"),
];

export const replyText =
  "This is a **scripted reply** from the mock service. It streams in small pieces so you can check `reconnect`, ordering and cancel.\n\n- The text arrives word by word\n- Each word has its own `seq`\n\nStop the run with Cancel, or wait for it to finish.";

/**
 * DEV AND TEST ONLY: the "codemode" scenario's thread log (docs/code-mode.md). It replaces the log of t-approval with a search, a
 * describe, a finished run, a run that paused on an approval, and the approval itself with a `via`. The run records behind
 * them are in mock/codemode.ts. The approval's `via` is display-only and not on the wire yet.
 */
export function codeModeLog(): WireThreadEvent[] {
  const server = "mcp__orbyn_engineering__";
  const script = ["const all = await tools.orbyn_thread_list({});", "const failed = [];", "for (const t of all) {", "  const r = await tools.orbyn_thread_read({ thread_id: t.id });", '  if (r.status === "failed") failed.push(t.id);', "}", "console.log(failed.length + ' of ' + all.length + ' failed');", "await tools.orbyn_thread_send({ thread_id: failed[0], prompt: 'Re-run the failing test and report back.' });", "return failed;"].join("\n");
  const first = (id: string, runId: string, status: "completed" | "paused") =>
    tool(id, `${server}orbyn_code_run`, JSON.stringify({ code: script }), JSON.stringify(status === "completed" ? { status, runId, result: ["t_52"], logs: ["1 of 3 failed"] } : { status, runId, pending: [{ tool: "orbyn_thread_send", call: 5 }] }));
  return sequence(
    logOf("t-approval", "r-approval", -360, [
      { type: "RUN_STARTED", threadId: "t-approval", runId: "r-approval" },
      ...user("u1", "Find the threads that failed and ask the first one to re-run its test."),
      ...assistant("a0", "I will check every thread with one script instead of one call each."),
      ...tool("c1", `${server}orbyn_code_search`, '{"query":"send a message to a thread","detail":"summary","limit":10}', JSON.stringify({ results: [{ path: "orbyn_thread_send", description: "Queue a message on a thread." }, { path: "orbyn_thread_search", description: "Threads in this project matching every word." }] })),
      ...tool("c2", `${server}orbyn_code_describe`, '{"paths":["orbyn_thread_send","orbyn_thread_sned"]}', JSON.stringify({ declarations: ["/** Queue a message on a thread. */\ndeclare function orbyn_thread_send(args: {\n  thread_id: string;\n  prompt: string;\n}): Promise<unknown>;"], unknown: ["orbyn_thread_sned"] })),
      ...first("c3", "run_done", "completed"),
      ...first("c4", "run_paused", "paused"),
      codeModeApprovalSnapshot(),
    ]),
  );
}

const codeModeApprovalSnapshot = (): AgUiEvent => approvalSnapshot(codeModeApproval());

/** MOCK ONLY: the pending approval an inner call of the paused run asked for, with the `via` the backend will add. */
export function codeModeApproval(): Approval {
  return {
    id: "ap-code",
    thread_id: "t-approval",
    run_id: "r-approval",
    kind: "tool",
    summary: "Use orbyn_project_create in /Users/dev/code/orbyn-planner-experiments",
    detail: { tool: "orbyn_project_create", folder: "/Users/dev/code/orbyn-planner-experiments", name: "Planner experiments", options: { git_init: true, template: "empty" }, files: ["README.md", "notes/ideas.md"] },
    state: "pending",
    decided_by: null,
    decided_at: null,
    created_at: iso(-60),
    via: { code_run: "run_paused", call: 5, script_sha256: "3f9a1c8d2b7e4f60a1b2c3d4e5f60718293a4b5c6d7e8f9012345678901e07" },
  } as Approval;
}
