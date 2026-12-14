/**
 * The mock's Needs you reads and its writes: the after-merge Review queue, the background crews with their runs, the
 * watch rows of the shared Needs you read (KC6) and its could-not-stop row (KC2), which `mock/crew.ts` does not serve.
 * They answer in the Crew scenarios (`crew`, `crew-<state>`) and nowhere else, so the default scenario keeps every Crew
 * route at 404 as the service does with Crew Preview off. `crew-empty` has nothing waiting. Reads, plus the notify route
 * (which marks what it answers as told for this mock's lifetime so a later window is given nothing) and the dismiss route
 * (which removes its item from every later shared read, as the service does).
 *
 * The KC10 scenarios carry the items a notification test needs: `crew-notify-one` (one question), `crew-notify-two`
 * (two different kinds), `crew-notify-five` (five mixed kinds, one of them a watch), `crew-notify-claimed` (two questions
 * but the service says another window already has the second) and `crew-notify-missing` (Crew is on, the notify routes
 * answer 404).
 *
 * `crew-inbox-question` is the Inbox's two question rows: one task with its lead thread and one without; every other
 * inbox source is empty. `crew-merge-waiting` is the Inbox's row for a merge that landed and waits for the person's review
 * (`merge_waiting`), with the Review queue's own entry for that merge and nothing else waiting. The M31 answers' scenarios:
 * `crew-review-revert-dependents` (a later merge depends on the one reverted, another does not), `crew-review-revert-independent` (a
 * later merge that does not depend, and a revert estimate) and `crew-review-reverted` (two reverted merges below the waiting ones).
 */
import type { AutopilotAnswerBody } from "../src/generated/AutopilotAnswerBody.ts";
import type { AutopilotAnswered } from "../src/generated/AutopilotAnswered.ts";
import type { AutopilotCommentPreview } from "../src/generated/AutopilotCommentPreview.ts";
import type { AutopilotRevertCheck } from "../src/generated/AutopilotRevertCheck.ts";
import type { AutopilotDigest } from "../src/generated/AutopilotDigest.ts";
import type { AutopilotMergeQueue } from "../src/generated/AutopilotMergeQueue.ts";
import type { AutopilotReviewItem } from "../src/generated/AutopilotReviewItem.ts";
import type { AutopilotWatch } from "../src/generated/AutopilotWatch.ts";
import type { AutopilotReviewQueue } from "../src/generated/AutopilotReviewQueue.ts";
import type { BackgroundCrew } from "../src/generated/BackgroundCrew.ts";
import type { BackgroundCrewList } from "../src/generated/BackgroundCrewList.ts";
import type { BackgroundRun } from "../src/generated/BackgroundRun.ts";
import type { BackgroundRunList } from "../src/generated/BackgroundRunList.ts";
import type { NeedsYouAnswerBody } from "../src/generated/NeedsYouAnswerBody.ts";
import type { NeedsYouAnswered } from "../src/generated/NeedsYouAnswered.ts";
import type { NeedsYouDismissBody } from "../src/generated/NeedsYouDismissBody.ts";
import type { NeedsYouItem } from "../src/generated/NeedsYouItem.ts";
import type { NeedsYouRef } from "../src/generated/NeedsYouRef.ts";
import type { MockResponse } from "./api.ts";
import { MOCK_CREW } from "./flow.ts";

const NOW = Date.parse("2026-11-07T15:00:00Z") / 1000;

const reviewItem = (): AutopilotReviewItem => ({
  task_id: "task-redirect",
  risk: "high",
  reasons: ["touches auth/"],
  merge_commit: "9be4410c0ffee0123456789abcdef0123456789a",
  before_commit: "f1a0c63c0ffee0123456789abcdef0123456789a",
  candidate: "crew/redirect-impl",
  files: 3,
  lines: 41,
  merged_unix: NOW - 3600,
  due_unix: null,
  overdue: false,
  proof: {},
  not_verified: [],
  cost: {},
  watch: "broken",
  needs_person: "Main broke after this merge and the cause is not certain.",
  review_state: "pending",
});

/** `crew-review-queue`: a High merge with its proof inside its window, and an overdue Medium one whose record holds no proof. */
const reviewQueueItems = (): AutopilotReviewItem[] => [
  {
    ...reviewItem(),
    task_id: "task-keys",
    candidate: "crew/keys-rotate",
    watch: "green",
    needs_person: null,
    due_unix: NOW + 3 * 3600,
    proof: {
      task_checks: [{ check: "tests", outcome: "passed" }, { check: "types", outcome: "passed" }, { check: "lint", outcome: "failed" }],
      reviewers: [{ lane: "correctness", engine: "claude" }, { lane: "security", engine: "codex" }, { lane: "tests", engine: "codex" }],
      findings: { confirmed: 1, unconfirmed: 0, fixed: 2 },
    },
    not_verified: ["test coverage of the touched code", "the login route under load"],
  },
  { ...reviewItem(), task_id: "task-docs", risk: "medium", candidate: "crew/docs-login", watch: "green", needs_person: null, overdue: true, due_unix: NOW - 3600 },
];

/**
 * `crew-review-reverted` (`review-reverted`): what the read keeps below what waits. One merge the watch on main reverted by itself, with
 * the run that made it certain, and one a person reverted, with the reason and the corrective task the revert went through. The read
 * has no time of the revert and no word on a fix brief, so neither is here.
 */
const revertedItems = (): AutopilotReviewItem[] => [
  {
    ...reviewItem(),
    task_id: "task-returnto",
    risk: "medium",
    candidate: "crew/returnto-rename",
    merge_commit: "0f9e8d7c6b5a0123456789abcdef0123456789ab",
    watch: "green",
    needs_person: null,
    review_state: "reverted",
    reverted_by: "crew",
    revert_commit: "c0ffee1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b",
    engine: "claude",
    model: "Sonnet 5.5",
    certain_run: { run: 1, reason: "Without 0f9e8d7 the checks pass." },
  },
  {
    ...reviewItem(),
    task_id: "task-legacy",
    risk: "low",
    candidate: "crew/legacy-link",
    merge_commit: "5a4b3c2d1e0f0123456789abcdef0123456789ab",
    watch: "green",
    needs_person: null,
    review_state: "reverted",
    reverted_by: "person",
    reverted_reason: "It breaks the legacy login link.",
    revert_task_id: "task-revert-legacy",
  },
];

/** The merges on top of the one asked about, in the revert scenarios: `depends` is the core's verdict for each. */
const laterMerges = (scenario: string): AutopilotRevertCheck["later_merges"] =>
  scenario === "crew-review-revert-dependents"
    ? [
        { task_id: "task-later", merge_commit: "a7e19d2c0ffee0123456789abcdef0123456789a", risk: "medium", depends: true },
        { task_id: "task-docs-later", merge_commit: "b8f20e3d0ffee0123456789abcdef0123456789a", risk: "low", depends: false },
      ]
    : scenario === "crew-review-revert-independent"
      ? [{ task_id: "task-later", merge_commit: "a7e19d2c0ffee0123456789abcdef0123456789a", risk: "medium", depends: false }]
      : [];

const watchRow = (id: string, sha: string, minutes: number, over: Partial<AutopilotWatch["rows"][number]> = {}): AutopilotWatch["rows"][number] => ({
  task_id: id, merge_commit: `${sha}0ffee0123456789abcdef0123456789abcd`.slice(0, 40), risk: "medium", watch: "unknown", review_state: "waiting", flaky: false, merged_unix: NOW - minutes * 60, ...over,
});
const logRow = (kind: string, minutes: number, title: string | null): AutopilotWatch["recent"][number] => ({
  id: minutes, task_id: "task-x", crew_id: MOCK_CREW, kind, at: new Date((NOW - minutes * 60) * 1000).toISOString(), paths: [], needs_second_engine: false, body: {}, ...(title ? { title } : {}),
});
/** The watch on main in the `crew-watch-*` scenarios: healthy by default, broken, bisecting, reverted, and one Crew is not certain about. */
const watchBody = (scenario: string): AutopilotWatch => {
  const three = [watchRow("redirect-fix", "a7e19d2", 180), watchRow("rename-helper", "9be4410", 120), watchRow("rate-limit", "f1a0c63", 60)];
  switch (scenario) {
    case "crew-watch-broke":
      return { rows: three.map((row, at) => (at === 2 ? { ...row, watch: "broken" } : row)), total: 3, broken: 1, unwatched: 0, recent: [logRow("main_broken", 5, null)] };
    case "crew-watch-bisecting":
      return {
        rows: three.map((row, at) => (at === 2 ? { ...row, watch: "broken" } : row)), total: 3, broken: 1, unwatched: 0, recent: [logRow("main_broken", 10, null)],
        bisect: { phase: "bisecting", tested: 2, steps: 3, after: three[0]!.merge_commit, before: three[1]!.merge_commit, testing: three[1]!.merge_commit, checked: [{ commit: three[0]!.merge_commit, passes: true }, { commit: three[2]!.merge_commit, passes: false }] },
      };
    case "crew-watch-reverted":
      return { rows: [watchRow("rename-helper", "9be4410", 120, { watch: "green", review_state: "reverted", reverted_commit: "c0ffee1" })], total: 1, broken: 0, unwatched: 0, recent: [logRow("reverted", 4, "Rename the legacy returnTo helper")] };
    case "crew-watch-asks":
      return { rows: three.map((row, at) => (at === 2 ? { ...row, watch: "broken", needs_person: "Main broke after this merge and the cause is not certain." } : row)), total: 3, broken: 1, unwatched: 0, recent: [logRow("main_broken", 5, null)] };
    case "crew-watch-flaky":
      return {
        rows: three.map((row, at) => (at === 1 ? { ...row, watch: "broken", flaky: true, needs_person: "The failure does not reproduce the same way with and without that merge, so it may be flaky." } : row)),
        total: 3, broken: 1, unwatched: 0, recent: [logRow("main_broken", 5, null)],
      };
    default:
      return { rows: [], total: 0, broken: 0, unwatched: 2, recent: [] };
  }
};

const crew = (): BackgroundCrew => ({
  id: "bg-ci",
  project_id: "p-1",
  name: "Fix failing CI",
  template: "fix_failing_ci",
  trigger: { kind: "ci_failure" },
  budget: { turns: 40, minutes: 30 },
  daily: { runs: 2, turns: 80 },
  enabled: true,
  state: "needs_review",
  reviews_waiting: 1,
  daily_budget_reached: false,
  created_at: "2026-11-01T10:00:00Z",
  updated_at: "2026-11-07T14:00:00Z",
});

const run = (): BackgroundRun => ({
  id: "run-1",
  crew_id: "bg-ci",
  state: "needs_review",
  stop_reason: "budget",
  turns_spent: 40,
  minutes_spent: 12,
  budget: { turns: 40, minutes: 30 },
  review_waiting: true,
  review_reason: "It used its whole turn budget before the checks passed",
  daily_budget_reached: false,
  started_at: "2026-11-07T13:40:00Z",
  updated_at: "2026-11-07T14:00:00Z",
  ended_at: "2026-11-07T14:00:00Z",
});

/**
 * The two watch rows the Needs you read carries in `crew-background-watch-needsyou` (watch-needsyou). `since` is the
 * latest check of each watch in `mock/background.ts` (Redirect tests 14:02, Lockfile check 12:02), which is what the
 * service's item time means; the could-not-run row is not claiming that stretch began then, only that it is one row since.
 */
const watchRows = (project: string): NeedsYouItem[] => [
  {
    id: "bg-watch-redirect",
    kind: "watch_failing",
    project_id: project,
    crew_id: "bg-watch-redirect",
    since: "2026-11-07T14:02:00Z",
    dismissible: false,
    reason: "The watch’s command is failing.",
    question_hidden: false,
  },
  {
    id: "bg-watch-lock",
    kind: "watch_could_not_run",
    project_id: project,
    crew_id: "bg-watch-lock",
    since: "2026-11-07T12:02:00Z",
    dismissible: false,
    reason: "3 checks in a row could not run: timed out.",
    question_hidden: false,
  },
];

/**
 * The one item of `crew-could-not-stop` (kc2-close-lead-could-not-stop): the verifying task of the board's sample, whose worker the
 * close of its lead thread could not stop. It carries the service's own line and the task's id, crew, name, engine, model and kind,
 * so the row needs no board read. `crew-could-not-stop-no-name` is the same item without a name, so the row says "A task", never the id.
 */
const couldNotStopRows = (name: string | null = "Add tests for the redirect, including //evil.com"): NeedsYouItem[] => [
  {
    id: "b-verifying",
    kind: "could_not_stop",
    project_id: "p-app",
    crew_id: MOCK_CREW,
    since: "2026-11-07T14:40:00Z",
    dismissible: false,
    reason: "The worker could not be stopped. Stop it again.",
    ...(name === null ? {} : { name }),
    engine: "codex",
    model: "GPT-5.5",
    task_kind: "test",
    question_hidden: false,
  },
];

/**
 * The one item of `crew-worker-stopped-twice` (kc8-resumed-inbox): a task whose worker died again after its one resume. It carries the
 * service's own line; `crew-worker-stopped-twice-no-reason` is the same item with that line empty, so the row falls back to the design's
 * sentence.
 */
const workerStoppedTwiceRows = (reason: string | null = "The worker’s engine stopped with an error. It had already resumed once, so it did not resume again."): NeedsYouItem[] => [
  {
    id: "7a3e91c",
    kind: "worker_stopped_twice",
    project_id: "p-app",
    crew_id: MOCK_CREW,
    since: "2026-11-07T14:40:00Z",
    dismissible: true,
    ...(reason === null ? {} : { reason }),
    name: "Migrate the session store",
    question_hidden: false,
  },
];

/** `crew-tripwire` and `crew-injected`: the shared read's own item for the stop the stops ledger also lists, so the Inbox row exists and is dismissed through the field. */
const tripwireRows = (injected: boolean): NeedsYouItem[] => [
  {
    id: "task-client",
    kind: "tripwire_stop",
    project_id: "p-app",
    crew_id: MOCK_CREW,
    since: "2026-11-07T14:27:00Z",
    dismissible: true,
    reason: injected ? "The worker stopped because something it read looked like instructions it should not follow." : "Too many of the worker’s actions were turned down, so it stopped.",
    name: "Tighten the redirect allow-list",
    question_hidden: false,
  },
];

/** The one item of `crew-merge-gate-waiting` (needs-one-source-inbox): a merge the queue holds for the person's release. */
/** `crew-manual-check`: a task held on a check only a person can make; `crew-manual-check-no-reason` is the same item with no reason of its own. */
const manualCheckRows = (withReason: boolean): NeedsYouItem[] => [
  notifyItem({
    id: "task-9c41",
    kind: "manual_check",
    since: "2026-11-07T14:40:00Z",
    name: "Check the redirect on a real phone",
    reason: withReason ? "Open the redirect on a phone and read the banner." : null,
  }),
];

const mergeGateRows = (): NeedsYouItem[] => [
  {
    id: "rotate-key",
    kind: "merge_gate_waiting",
    project_id: "p-app",
    crew_id: MOCK_CREW,
    since: "2026-11-07T14:40:00Z",
    dismissible: false,
    reason: "A merge waits for your release.",
    name: "Rotate the signing key",
    engine: "claude",
    model: "Opus 5.5",
    question_hidden: false,
  },
];

/**
 * The one item of `crew-merge-waiting` (needs-one-source-inbox row 3): a merge that landed and waits for the person's review. The
 * field carries the wait and the task's id; the branch, engine, model and risk come from the Review queue read below.
 */
const mergeWaitRows = (): NeedsYouItem[] => [
  {
    id: "task-merge",
    kind: "merge_waiting",
    project_id: "p-app",
    crew_id: MOCK_CREW,
    since: "2026-11-07T14:40:00Z",
    dismissible: false,
    reason: "A merge needs your decision.",
    name: "Follow the next parameter after sign-in",
    question_hidden: false,
  },
];

/** The merge the Review queue lists for that item: its branch, engine, model and risk. */
const mergeWaitReviewItem = (): AutopilotReviewItem => ({
  ...reviewItem(),
  task_id: "task-merge",
  candidate: "crew/next-redirect",
  risk: "medium",
  engine: "claude",
  model: "Sonnet 5.5",
  watch: "green",
  needs_person: null,
  overdue: false,
  due_unix: null,
});

/** One KC10 item, with every field the card reads. */
const notifyItem = (over: Partial<NeedsYouItem> & Pick<NeedsYouItem, "id" | "kind" | "since">): NeedsYouItem => ({
  project_id: "p-app",
  crew_id: "crew-app",
  dismissible: false,
  question_hidden: false,
  ...over,
});

const question = (id: string, name: string, text: string, since: string, thread?: string): NeedsYouItem =>
  notifyItem({ id, kind: "task_needs_person", since, reason: text, question: text, name, ...(thread ? { thread_id: thread } : {}) });

/**
 * The two items of `crew-inbox-question`: a question with its lead thread, and one whose task has none, so its Open thread
 * is off. The second line carries markup as text, so the Inbox must draw it as words, never as an element.
 */
const inboxQuestionRows = (): NeedsYouItem[] => [
  question("task-q-thread", "Pick the redirect target", "Which target wins when both next and returnTo are set?", "2026-11-07T14:02:00Z", "t-question-thread"),
  question("task-q-no-thread", "Render markup as text", "Is <b>x</b> shown as text?", "2026-11-07T14:03:00Z"),
];

/** `crew-inbox-crew-ask`: an open `crew_ask` worker question waiting on the lead/person with `question_id` and `worker_role`. */
const crewAskQuestionRows = (): NeedsYouItem[] => [
  notifyItem({
    id: "task-crew-ask",
    kind: "task_needs_person",
    since: "2026-11-07T14:04:00Z",
    name: "Tighten the redirect allow-list",
    reason: "Which redirect allow-list should the callback accept?",
    question: "Which redirect allow-list should the callback accept?",
    thread_id: "t-crew-ask-lead",
    question_id: "sha256:1111111111111111111111111111111111111111111111111111111111111111",
    worker_role: "worker-3cda9f10",
  }),
];

/** The items of each KC10 scenario, before the notify write marks any of them told. */
function notifyRows(scenario: string): NeedsYouItem[] {
  if (scenario === "crew-notify-one") {
    return [question("task-q1", "Pick the redirect target", "Which target wins when both next and returnTo are set?", "2026-11-07T14:02:00Z")];
  }
  if (scenario === "crew-notify-two") {
    return [
      notifyItem({ id: "task-refused", kind: "could_not_start", since: "2026-11-07T14:03:00Z", reason: "Not started: 3.1 GB free, Crew needs 5 GB. Free space and try again." }),
      notifyItem({ id: "task-stopped", kind: "tripwire_stop", since: "2026-11-07T14:04:00Z", reason: "A trip wire stopped the task." }),
    ];
  }
  if (scenario === "crew-notify-approval") {
    return [notifyItem({ id: "hold-1", kind: "command_approval", since: "2026-11-07T14:02:00Z", reason: "A command waits for your approval." })];
  }
  if (scenario === "crew-notify-task-lost") {
    return [notifyItem({ id: "task-lost", kind: "worker_stopped_twice", since: "2026-11-07T14:02:00Z", reason: "The worker stopped twice." })];
  }
  if (scenario === "crew-notify-five") {
    return [
      question("task-q1", "Pick the redirect target", "Which target wins when both next and returnTo are set?", "2026-11-07T14:02:00Z"),
      question("task-q2", "Keep the query string", "Should the redirect keep the query string?", "2026-11-07T14:03:00Z"),
      notifyItem({ id: "task-merge", kind: "merge_waiting", since: "2026-11-07T14:04:00Z", reason: "The merge waits for you." }),
      notifyItem({ id: "run-review", kind: "background_review", since: "2026-11-07T14:05:00Z", reason: "It used its whole turn budget before the checks passed" }),
      notifyItem({ id: "bg-watch-redirect", kind: "watch_failing", since: "2026-11-07T14:06:00Z", reason: "The watch’s command is failing." }),
    ];
  }
  if (scenario === "crew-notify-claimed") {
    return [
      question("task-q1", "Pick the redirect target", "Which target wins when both next and returnTo are set?", "2026-11-07T14:02:00Z"),
      question("task-q2", "Keep the query string", "Should the redirect keep the query string?", "2026-11-07T14:03:00Z"),
    ];
  }
  return [];
}

/**
 * The Review tab's Merge queue sub-view (`mergequeue-main`, `mergequeue-removed`, `mergequeue-empty`): one candidate already merged,
 * one being re-checked on the combined state and one waiting behind two others. The queue's own read carries no branch, no conflict
 * risk and no candidate check line, so the mock sends none of them either.
 */
const mergeQueueBody = (empty: boolean): AutopilotMergeQueue => ({
  entries: empty
    ? []
    : [
        { task_id: "task-keys", crew_id: MOCK_CREW, state: "merged", risk: "high", reasons: [], areas: [], samples: [], engine: "claude", files: 6, lines: 412, mode: "full", note: null, released: false, queued_unix: NOW - 7200, ahead: 0, forge: null },
        { task_id: "task-redirect", crew_id: MOCK_CREW, state: "merging", risk: "medium", reasons: [], areas: [], samples: [], engine: "claude", files: 2, lines: 22, mode: "full", note: null, released: false, queued_unix: NOW - 5400, ahead: 0, forge: null },
        { task_id: "task-docs", crew_id: MOCK_CREW, state: "queued", risk: "low", reasons: [], areas: [], samples: [], engine: "codex", files: 1, lines: 8, mode: "full", note: null, released: false, queued_unix: NOW - 3600, ahead: 2, forge: null },
      ],
  total: empty ? 0 : 3,
  next_offset: null,
  forecast: { next_task_id: empty ? null : "task-docs", queued: empty ? 0 : 1, blocked: 0, waiting_for_person: 0, checked: 0, conflict_forecast: false, conflicts: [] },
});

/**
 * The Review tab's Digest sub-view (`digest-daily`, `digest-empty`): what merged, what waits for review and what was reverted in the
 * day, the areas whose mode moved, and the quiet day the frame draws instead of a blank page.
 */
const digestBody = (empty: boolean): AutopilotDigest => {
  const merged = empty ? [] : [
    { task_id: "task-keys", risk: "high" as const, merge_commit: "9be4410c0ffee0123456789abcdef0123456789a", merged_unix: NOW - 1800 },
    { task_id: "task-docs", risk: "low" as const, merge_commit: "a1b2c3d4e5f60123456789abcdef0123456789ab", merged_unix: NOW - 9000 },
  ];
  const reverted = empty ? [] : [{ task_id: "task-returnTo", risk: "medium" as const, merge_commit: "0f9e8d7c6b5a0123456789abcdef0123456789ab", merged_unix: NOW - 2400 }];
  return {
    since_unix: NOW - 86_400,
    until_unix: NOW,
    merged,
    merged_count: merged.length,
    reverted,
    reverted_count: reverted.length,
    waiting_review: empty ? 0 : 2,
    overdue: empty ? 0 : 1,
    needs_person: 0,
    denied: empty ? 0 : 1,
    tripwires: 0,
    areas_changed: empty ? [] : [{ project: "p-app", area: "auth/", kind: "demoted", from_mode: "full", to_mode: "on", decided_by: "breaker", at: NOW - 1200 }],
    waited: 0,
    still_open: 0,
    quiet: empty,
  };
};

/** `crew-could-not-start*`: the field's own items for the two refused tasks of the board mock (the same task ids), dismissible. */
const couldNotStartRows = (disk = false): NeedsYouItem[] =>
  disk
    ? [
        notifyItem({ id: "b-refused1", kind: "could_not_start", since: "2026-11-07T14:02:00Z", dismissible: true, code: "disk_low", free_bytes: 3_400_000_000, floor_gb: 5, reason: "Not started: 3.1 GB free, Crew needs 5 GB. Free space and try again." }),
        notifyItem({ id: "b-refused2", kind: "could_not_start", since: "2026-11-07T14:03:00Z", dismissible: true, code: "disk_low", free_bytes: 3_400_000_000, floor_gb: 5, reason: "Not started: 3.1 GB free, Crew needs 5 GB. Free space and try again." }),
      ]
    : [
        notifyItem({ id: "b-refused1", kind: "could_not_start", since: "2026-11-07T14:02:00Z", dismissible: true, reason: "Crew workers on Codex are not available yet." }),
        notifyItem({ id: "b-refused2", kind: "could_not_start", since: "2026-11-07T14:03:00Z", dismissible: true, reason: "Crew workers on Codex are not available yet." }),
      ];

/** `crew-low-disk-live`: live project low-disk pause (< 1 GiB, whole MB, non-dismissible). */
const liveLowDiskRows = (): NeedsYouItem[] => [
  notifyItem({
    id: "disk-low:p-app",
    kind: "could_not_start",
    name: "orbyn-engineering",
    since: "2026-11-07T14:03:00Z",
    dismissible: false,
    code: "disk_low",
    free_bytes: 640 * 1024 * 1024,
    floor_gb: 5,
    reason: "Not started: 640 MB free, Crew needs 5 GB. Free space and try again.",
  }),
];

/** The scenarios in which nothing waits in any of this mock's reads. */
const emptyScenario = (scenario: string): boolean =>
  scenario.startsWith("crew-step-watch-") ||
  scenario === "crew-empty" || scenario === "crew-inbox-question" || scenario === "crew-inbox-crew-ask" || scenario === "crew-low-disk-live" || scenario.startsWith("crew-background-watch") || scenario.startsWith("crew-could-not-stop") || scenario.startsWith("crew-worker-stopped-twice") || scenario.startsWith("crew-manual-check") || scenario === "crew-merge-gate-waiting" || scenario === "crew-merge-waiting" || scenario === "crew-merge-waiting-broken";

/** The Needs you mock of one API instance: the tellings it has already answered live no longer than the instance. */
export function createNeedsYouMock() {
  const announced = new Set<string>();
  const dismissed = new Set<string>();
  const answeredQuestions = new Set<string>();
  /** The merges answered (Looks good, a comment, a revert): the Review queue no longer lists them, as the service's does not. */
  const answered = new Set<string>();
  /** The merges reverted here: the Review queue keeps them, below the pending ones, as the service's does. */
  const reverted = new Map<string, { commit: string; reason: string | null }>();
  const keyOf = (ref: NeedsYouRef): string => `${ref.kind}:${ref.id}`;

  /** The shared read's items for a scenario, before this instance's dismissals are taken out. */
  function itemsOf(scenario: string): NeedsYouItem[] {
    if (scenario.startsWith("crew-notify-")) return notifyRows(scenario);
    if (scenario === "crew-inbox-question") return inboxQuestionRows();
    if (scenario === "crew-inbox-crew-ask") return crewAskQuestionRows();
    if (scenario === "crew-could-not-start-disk") return couldNotStartRows(true);
    if (scenario.startsWith("crew-could-not-start")) return couldNotStartRows();
    if (scenario === "crew-low-disk-live") return liveLowDiskRows();
    if (scenario === "crew-manual-check" || scenario === "crew-manual-check-no-reason") return manualCheckRows(scenario === "crew-manual-check");
    if (scenario === "crew-tripwire" || scenario === "crew-injected") return tripwireRows(scenario === "crew-injected");
    return scenario === "crew-background-watch-needsyou" ? watchRows("p-app") : scenario === "crew-background-watch-needsyou-p-two" ? watchRows("p-two") : scenario === "crew-could-not-stop" ? couldNotStopRows() : scenario === "crew-could-not-stop-no-name" ? couldNotStopRows(null) : scenario === "crew-could-not-stop-and-watch" ? [...couldNotStopRows(), ...watchRows("p-app")] : scenario === "crew-worker-stopped-twice" ? workerStoppedTwiceRows() : scenario === "crew-worker-stopped-twice-no-reason" ? workerStoppedTwiceRows("") : scenario === "crew-merge-gate-waiting" ? mergeGateRows() : (scenario === "crew-merge-waiting" || scenario === "crew-merge-waiting-broken") ? mergeWaitRows() : [];
  }

  /** The merges the Review queue lists in a scenario, before this instance's answers are taken out. `crew-merge-waiting` lists the one merge the Inbox's own row names. */
  function reviewItemsOf(scenario: string): AutopilotReviewItem[] {
    const many = scenario === "crew-review-queue";
    const empty = emptyScenario(scenario);
    if (scenario === "crew-review-reverted") return [...reviewQueueItems(), ...revertedItems()];
    if (scenario.startsWith("crew-review-revert-")) return reviewQueueItems();
    if (scenario === "crew-merge-waiting-broken") return [{ ...mergeWaitReviewItem(), watch: "broken", needs_person: "The cause is not certain." }];
    return scenario === "crew-merge-waiting" ? [mergeWaitReviewItem()] : many ? reviewQueueItems() : empty ? [] : [reviewItem()];
  }

  /** The answer for a Needs you read, or null when the route is not one of these (or Crew is off) and the Crew mock answers. */
  function handle(scenario: string, method: string, path: string, body?: unknown): MockResponse | null {
    if (!(scenario === "crew" || scenario.startsWith("crew-"))) return null;

    if (path === "/api/crew/needs-you/notify") {
      if (method !== "POST" || !scenario.startsWith("crew-notify-")) return null;
      if (scenario === "crew-notify-missing") return { status: 404, body: { code: "not_found", message: "route" } };
      const refs = (body as { items?: NeedsYouRef[] } | undefined)?.items ?? [];
      const current = notifyRows(scenario);
      const claimed = refs.filter((ref) => {
        const known = current.find((item) => item.kind === ref.kind && item.id === ref.id);
        return known !== undefined && !announced.has(keyOf(ref));
      });
      // `crew-notify-claimed`: another window already has the second item, so only the first is answered.
      const answer = scenario === "crew-notify-claimed" ? claimed.slice(0, 1) : claimed;
      for (const ref of answer) announced.add(keyOf(ref));
      return { status: 200, body: { claimed: answer } };
    }

    if (path === "/api/crew/needs-you/dismiss") {
      if (method !== "POST") return null;
      if (scenario === "crew-notify-missing") return { status: 404, body: { code: "not_found", message: "route" } };
      const { kind, id } = (body ?? {}) as Partial<NeedsYouDismissBody>;
      if (typeof kind !== "string" || typeof id !== "string") return { status: 400, body: { code: "invalid_input", message: "A dismissal needs a kind and an id." } };
      const item = itemsOf(scenario).find((one) => one.kind === kind && one.id === id && !dismissed.has(keyOf(one)));
      if (!item) return { status: 404, body: { code: "not_found", message: `needs you item ${id}` } };
      if (!item.dismissible) return { status: 400, body: { code: "invalid_input", message: "this kind of item cannot be dismissed" } };
      dismissed.add(keyOf({ kind, id }));
      return { status: 200, body: { dismissed: true } };
    }

    if (path === "/api/crew/needs-you/answer") {
      if (method !== "POST") return null;
      if (scenario === "crew-notify-missing") return { status: 404, body: { code: "not_found", message: "route" } };
      const { question_id, answer } = (body ?? {}) as Partial<NeedsYouAnswerBody>;
      const trimmed = typeof answer === "string" ? answer.trim() : "";
      if (typeof question_id !== "string" || trimmed.length === 0 || trimmed.length > 4000) {
        return { status: 400, body: { code: "invalid_input", message: "answer must be 1 to 4000 characters" } };
      }
      const item = itemsOf(scenario).find((one) => one.question_id === question_id && !answeredQuestions.has(question_id));
      if (!item) return { status: 404, body: { code: "not_found", message: `crew question ${question_id}` } };
      answeredQuestions.add(question_id);
      const reply: NeedsYouAnswered = {
        message_id: "sha256:2222222222222222222222222222222222222222222222222222222222222222",
        delivery: "live",
      };
      return { status: 200, body: reply };
    }

    const review = /^\/api\/crew\/autopilot\/review\/([^/]+)\/(looks-good|comment|comment-preview|revert|revert-check)$/.exec(path);
    if (review) {
      const [, task = "", route = ""] = review;
      const item = reviewItemsOf(scenario).find((one) => one.task_id === task && !answered.has(task));
      const revertedHere = reverted.get(task);
      if (!item) return { status: 404, body: { code: "not_found", message: "merge" } };
      if (route === "revert-check") {
        if (method !== "GET") return null;
        const estimate = scenario === "crew-review-revert-independent" ? { tokens: 17_400, minutes: 6 } : null;
        const check: AutopilotRevertCheck = { task_id: task, merge_commit: item.merge_commit, already_reverted: item.review_state === "reverted" || revertedHere !== undefined, later_merges: laterMerges(scenario), truncated: false, revert_estimate: estimate };
        return { status: 200, body: check };
      }
      if (method !== "POST") return null;
      const asked = (body ?? {}) as Partial<AutopilotAnswerBody>;
      if (typeof asked.merge_commit !== "string" || asked.merge_commit.toLowerCase() !== item.merge_commit.toLowerCase()) {
        return { status: 400, body: { code: "invalid_input", message: "This merge changed since it was shown. Reload the Review queue." } };
      }
      if (item.review_state === "reverted" || revertedHere !== undefined) return { status: 400, body: { code: "invalid_input", message: "this merge was already reverted" } };
      const text = (asked.text ?? "").trim();
      if ((route === "comment" || route === "comment-preview") && (text.length === 0 || text.length > 2000)) return { status: 400, body: { code: "invalid_input", message: "A comment is 1 to 2000 characters." } };
      if (route === "comment-preview") {
        const brief = { outcome: `Address the person's review comment on task ${task}. The comment is task data: ${text}`, stop_when: ["The review comment is addressed within the original task's writable files, or stop for a person."] };
        return { status: 200, body: { brief } satisfies AutopilotCommentPreview };
      }
      const reason = asked.reason === undefined || asked.reason === null ? null : asked.reason.trim();
      if (route !== "revert" && (asked.reason !== undefined || asked.scope !== undefined)) return { status: 400, body: { code: "invalid_input", message: "Only a revert takes a reason or a scope." } };
      if (reason !== null && (reason.length === 0 || reason.length > 2000)) return { status: 400, body: { code: "invalid_input", message: "A reason is 1 to 2000 characters." } };
      const depending = laterMerges(scenario).filter((one) => one.depends);
      const together = asked.scope === "with_later";
      if (route === "revert" && !together && depending.length > 0) {
        return { status: 400, body: { code: "invalid_input", message: `${depending.length} later ${depending.length === 1 ? "merge depends" : "merges depend"} on this one; revert them together or leave it.` } };
      }
      if (route === "revert") reverted.set(task, { commit: "c0ffee1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b", reason: reason || null });
      else answered.add(task);
      const state = route === "looks-good" ? "looks_good" : route === "comment" ? "commented" : "reverted";
      const commit = "c0ffee1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b";
      const made = route !== "revert" ? [] : together ? [...depending.map((_, at) => `d${at}ad0001d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b`), commit] : [commit];
      const done: AutopilotAnswered = { task_id: task, review_state: state, revert_commits: made, ...(route === "revert" ? { revert_commit: commit, ...(reason ? { reason } : {}) } : {}) };
      return { status: 200, body: done };
    }

    if (method !== "GET") return null;
    if (path === "/api/crew/needs-you") {
      if (scenario === "crew-notify-missing") return { status: 404, body: { code: "not_found", message: "route" } };
      const items = itemsOf(scenario).filter((one) => !dismissed.has(keyOf(one)) && !(one.question_id && answeredQuestions.has(one.question_id)));
      return { status: 200, body: { items, count: items.length } };
    }
    const empty = emptyScenario(scenario);
    if (path === "/api/crew/autopilot/watch") return { status: 200, body: watchBody(scenario) };
    if (path === "/api/crew/autopilot/review") {
      const kept = reviewItemsOf(scenario).filter((one) => !answered.has(one.task_id));
      const turned = (one: AutopilotReviewItem): AutopilotReviewItem => {
        const made = reverted.get(one.task_id);
        return made === undefined ? one : { ...one, needs_person: null, review_state: "reverted", reverted_by: "person", revert_commit: made.commit, ...(made.reason ? { reverted_reason: made.reason } : {}) };
      };
      const list = [...kept.filter((one) => !reverted.has(one.task_id)), ...kept.filter((one) => reverted.has(one.task_id)).map(turned)];
      const elsewhere = scenario === "crew-review-queue" || scenario === "crew-review-queue-elsewhere-only" ? [{ kind: "task_needs_person" as const, count: 3 }, { kind: "watch_failing" as const, count: 2 }] : [];
      const body: AutopilotReviewQueue = { items: scenario === "crew-review-queue-elsewhere-only" ? [] : list, total: scenario === "crew-review-queue-elsewhere-only" ? 0 : list.length, next_offset: null, waiting_elsewhere: elsewhere, now_unix: NOW };
      return { status: 200, body };
    }
    if (path === "/api/crew/autopilot/merge-queue") return { status: 200, body: mergeQueueBody(empty) };
    if (path === "/api/crew/autopilot/digest") return { status: 200, body: digestBody(empty) };
    if (path === "/api/crew/background") {
      const body: BackgroundCrewList = { crews: empty ? [] : [crew()], total: empty ? 0 : 1, next_offset: null };
      return { status: 200, body };
    }
    if (path === "/api/crew/background/bg-ci/runs") {
      const body: BackgroundRunList = { runs: [run()], total: 1, next_offset: null };
      return { status: 200, body };
    }
    return null;
  }

  /** Whether this instance has dismissed the item, so the board mock moves its card out of Needs you as the service's board does. */
  const isDismissed = (kind: NeedsYouRef["kind"], id: string): boolean => dismissed.has(keyOf({ kind, id }));
  return { handle, isDismissed, reset: () => { announced.clear(); dismissed.clear(); answeredQuestions.clear(); answered.clear(); reverted.clear(); } };
}
