// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { AutopilotHeld } from "../../../generated/AutopilotHeld";
import type { AutopilotLogRow } from "../../../generated/AutopilotLogRow";
import type { AutopilotReviewItem } from "../../../generated/AutopilotReviewItem";
import type { BackgroundCrew } from "../../../generated/BackgroundCrew";
import type { BackgroundRun } from "../../../generated/BackgroundRun";
import { heldRow } from "../autopilot/approvals/held";
import type { AutopilotAreaRow } from "../../../generated/AutopilotAreaRow";
import type { NeedsYouItem } from "../../../generated/NeedsYouItem";
import { A_MERGE, A_TASK, autonomyItems, backgroundItems, couldNotStartItems, couldNotStopItems, heldItems, mainItems, manualCheckItems, mergeGateItems, MERGE_WAITING, mergeWaitItems, only, questionItems, QUESTION_WAITING, projectInbox, rank, repairProposalItems, stopItems, tripwireItems, viewOf, watchItems, WORKER_MAY_RUN, workerStoppedTwiceItems } from "./assemble";
import type { NeedsItem } from "./model";

const NOW = Date.parse("2026-11-12T15:04:00");

const hold = (over: Partial<AutopilotHeld> = {}): AutopilotHeld => ({
  id: "h1", task_id: "task-1", crew_id: "crew-1", kind: "command", command: "rm -rf build/\nsecond", reason: "Not in the brief", state: "held", readable: true, age_secs: 120, expires_in_secs: 480, ...over,
});
const rowsOf = (...items: AutopilotHeld[]) => items.flatMap((one) => heldRow(one, 600, NOW, null, false) ?? []);

const review = (over: Partial<AutopilotReviewItem> = {}): AutopilotReviewItem => ({
  task_id: "t-main", risk: "high", reasons: [], merge_commit: "9be4410c0ffee", before_commit: "f1a0c63", candidate: "crew/x", files: 1, lines: 2, merged_unix: 1_000, due_unix: null, overdue: false, proof: {}, not_verified: [], cost: {}, watch: "broken", needs_person: "cause unclear", review_state: "pending", ...over,
});

const wire = (over: Partial<AutopilotLogRow>): AutopilotLogRow => ({ id: 1, task_id: "task-client", crew_id: "c", kind: "tripwire", at: "2026-11-07T14:27:00", paths: [], needs_second_engine: false, body: { wire: "denials", in_a_row: 3, in_a_run: 3 }, ...over });

const crew = { id: "bg", name: "Fix failing CI", reviews_waiting: 1 } as BackgroundCrew;
const bgRun = (over: Partial<BackgroundRun> = {}): BackgroundRun => ({
  id: "r1", crew_id: "bg", state: "needs_review", turns_spent: 1, minutes_spent: 1, budget: { turns: 1, minutes: 1 }, review_waiting: true, daily_budget_reached: false, review_reason: "Budget reached", started_at: "2026-11-07T13:00:00Z", updated_at: "2026-11-07T14:00:00Z", ...over,
});

const limits = { inARow: 3, inARun: 20 };

const stuckItem = (over: Partial<NeedsYouItem> = {}): NeedsYouItem => ({
  id: "b-verifying",
  kind: "could_not_stop",
  project_id: "p-app",
  crew_id: "crew-redirect-0001",
  since: "2026-11-07T14:40:00Z",
  dismissible: false,
  reason: "The worker could not be stopped. Stop it again.",
  name: "Add tests for the redirect, including //evil.com",
  engine: "codex",
  model: "GPT-5.5",
  task_kind: "test",
  question_hidden: false,
  ...over,
});

const questionItem = (over: Partial<NeedsYouItem> = {}): NeedsYouItem => ({
  id: "task-q",
  kind: "task_needs_person",
  project_id: "p-app",
  crew_id: "crew-app",
  since: "2026-11-07T14:02:00Z",
  dismissible: false,
  reason: "Which target wins when both next and returnTo are set?",
  question: "Which target wins when both next and returnTo are set?",
  name: "Pick the redirect target",
  question_hidden: false,
  ...over,
});

describe("each source becomes one inbox row", () => {
  it("a held command that still waits is an approval with Approve and Deny; a decided or expired one is not an item", () => {
    const items = heldItems(rowsOf(hold(), hold({ id: "h2", state: "denied" }), hold({ id: "h3", state: "expired" }), hold({ id: "h4", state: "dismissed" })), NOW);
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({ id: "held:h1", kind: "approval", title: "rm -rf build/", from: A_TASK, ref: "h1", risk: null, undo: null, cost: null });
    expect(items[0]?.actions.map((one) => one.label)).toEqual(["Approve", "Deny"]);
    expect(items[0]?.since).toBe(NOW - 120_000);
  });

  it("a trip wire is a stopped task in the words the Approvals tab already uses; other ledger rows are not", () => {
    const items = stopItems([wire({ id: 7 }), wire({ id: 8, body: { wire: "injection" } }), wire({ id: 9, kind: "denied" })], limits);
    expect(items.map((one) => [one.id, one.title, one.from])).toEqual([
      ["stop:7:task-client:2026-11-07T14:27:00", "Stopped · too many denials", A_TASK],
      ["stop:8:task-client:2026-11-07T14:27:00", "Stopped · possible injected instructions", A_TASK],
    ]);
    expect(items[0]?.actions).toEqual([{ key: "open", label: "Open", primary: true }, { key: "dismiss", label: "Dismiss" }]);
    expect(items[0]?.cost).toBe("3 denials in a row stopped the task. Nothing else is blocked; the other tasks keep going.");
    expect(items[1]?.cost).toBe("A page the worker read contained text that looks like instructions. The task stopped before it ran anything the text asked for.");
    expect(stopItems([wire({ body: { wire: "denials", in_a_row: 1, in_a_run: 20 } })], limits)[0]?.cost).toContain("20 denials in one run");
  });

  it("only a break the crew was not certain about reaches Needs you; a plain after-merge review stays in the Review tab", () => {
    const items = mainItems([review(), review({ task_id: "t-plain", needs_person: null }), review({ task_id: "t-empty", needs_person: "" })]);
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({ id: "main:t-main", kind: "main", risk: "high", from: "Watch on main · 9be4410", cost: "Nothing has been reverted. Main stays as it is until you choose.", since: 1_000_000, overdue: false });
  });

  it("a break the field already names as a waiting merge is that merge's row, not a second Main row; the merge row says the break in words", () => {
    const field = { items: [{ id: "t-main", kind: "merge_waiting", project_id: "p", crew_id: "c", since: "2026-11-07T14:40:00Z", dismissible: false, question_hidden: false } as NeedsYouItem] };
    const queue = [review(), review({ task_id: "t-other" })];
    expect(mainItems(queue, field).map((one) => one.id)).toEqual(["main:t-other"]);
    const [wait] = mergeWaitItems(field, queue);
    expect(wait?.cost).toBe(`${MERGE_WAITING}. Main broke and the cause isn’t certain. Nothing has been reverted. Main stays as it is until you choose.`);
    expect(mergeWaitItems(field, [review({ needs_person: null })])[0]?.cost).toBe(MERGE_WAITING);
  });

  it("a trip wire stop is a row only when the needs-you field names it; the ledger only words it, and a budget stop has no ledger row", () => {
    const stop = (over: Partial<NeedsYouItem>): NeedsYouItem => ({ id: "task-client", kind: "tripwire_stop", project_id: "p", crew_id: "c", since: "2026-11-07T14:27:00Z", dismissible: true, reason: "Too many of the worker’s actions were turned down, so it stopped.", name: "Tighten the redirect allow-list", question_hidden: false, ...over });
    // The ledger lists a stop the field no longer does (it was dismissed): no row.
    expect(tripwireItems({ items: [] }, [wire({ id: 7 })], limits)).toEqual([]);
    const [worded] = tripwireItems({ items: [stop({})] }, [wire({ id: 7 })], limits);
    expect(worded).toMatchObject({ id: "stop:task-client:2026-11-07T14:27:00Z", kind: "stopped", title: "Stopped · too many denials", from: "Tighten the redirect allow-list", ref: "task-client", serviceKind: "tripwire_stop", serviceId: "task-client", dismissible: true });
    expect(worded?.cost).toBe("3 denials in a row stopped the task. Nothing else is blocked; the other tasks keep going.");
    expect(worded?.actions.map((one) => one.key)).toEqual(["open", "dismiss"]);
    // No ledger row (a budget stop writes none): the field's own sentence, and a title that says budget.
    const [budget] = tripwireItems({ items: [stop({ id: "t-budget", reason: "The task used up its budget, so the worker stopped." })] }, [wire({ id: 7 })], limits);
    expect([budget?.title, budget?.cost, budget?.ref]).toEqual(["Stopped · budget", "The task used up its budget, so the worker stopped.", "t-budget"]);
    // The ledger not read yet or failed: the field alone still draws the row.
    expect(tripwireItems({ items: [stop({ reason: null })] }, undefined, limits)[0]).toMatchObject({ title: "Stopped", cost: "A trip wire stopped the task." });
    // Another kind of item is not a stop.
    expect(tripwireItems({ items: [stop({ kind: "could_not_stop" })] }, [], limits)).toEqual([]);
  });

  it("a background run waiting on you is Paused: budget reached, or Needs approval with its reason; a run not waiting is not an item", () => {
    const items = backgroundItems([{ crew, runs: [bgRun({ stop_reason: "budget" }), bgRun({ id: "r2", review_reason: null }), bgRun({ id: "r4", review_reason: "Checks failed twice" }), bgRun({ id: "r3", review_waiting: false })] }]);
    expect(items.map((one) => [one.id, one.kind, one.title, one.cost, one.from, one.ref])).toEqual([
      ["background:r1", "background", "Paused: budget reached", "The run stopped at its budget. The budget cannot be changed; turn the crew off, or create a new crew with a bigger budget.", "Background crew · Fix failing CI", "bg"],
      ["background:r2", "background", "Needs approval", "A command is held for your approval before the run can go on.", "Background crew · Fix failing CI", "bg"],
      ["background:r4", "background", "Needs approval", "Checks failed twice", "Background crew · Fix failing CI", "bg"],
    ]);
    expect(items.every((one) => one.risk === null)).toBe(true);
  });

  it("a watch that turned failing and one whose checks could not run are two rows, each opened at its own watch", () => {
    const items = watchItems({
      items: [
        { id: "bg-watch-redirect", kind: "watch_failing", project_id: "p", crew_id: "bg-watch-redirect", since: "2026-11-07T14:02:00Z", dismissible: false, reason: "The watch’s command is failing.", question_hidden: false },
        { id: "bg-watch-lock", kind: "watch_could_not_run", project_id: "p", crew_id: "bg-watch-lock", since: "2026-11-07T12:02:00Z", dismissible: false, reason: "3 checks in a row could not run: timed out.", question_hidden: false },
      ],
      names: { "bg-watch-redirect": "Redirect tests", "bg-watch-lock": "Lockfile check" },
    });
    expect(items.map((one) => [one.id, one.kind, one.title, one.ref])).toEqual([
      ["watch:bg-watch-redirect", "background", "Watch failing: Redirect tests", "bg-watch-redirect"],
      ["watch:bg-watch-lock", "background", "Watch could not run: Lockfile check", "bg-watch-lock"],
    ]);
    expect(items[0]?.from).toMatch(/^Watch · Redirect tests · turned failing /);
    expect(items[1]?.from).toMatch(/^Watch · Lockfile check · 3 checks in a row · one row since /);
    expect(items[0]?.cost).toBe("The watch’s command is failing. This is raised once for this change and is meant not to repeat while the check keeps failing. It resolves itself when a check passes.");
    expect(items[1]?.cost).toBe("3 checks in a row could not run: timed out. One row for the whole stretch: it is updated at each later check, not repeated, and it resolves itself when a check passes.");
    expect(items.map((one) => one.actions)).toEqual([[{ key: "open", label: "Open", primary: true }], [{ key: "open", label: "Open", primary: true }]]);
    expect(items.every((one) => one.risk === null && one.undo === null)).toBe(true);
  });

  it("a task whose worker could not be stopped names and routes itself from the item, with Stop again and Open task", () => {
    const items = couldNotStopItems({ items: [stuckItem()] });
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({
      id: "stuck:b-verifying",
      kind: "could_not_stop",
      title: "Add tests for the redirect, including //evil.com",
      from: "codex · GPT-5.5",
      engine: "codex",
      cost: "The worker could not be stopped. Stop it again.",
      since: Date.parse("2026-11-07T14:40:00Z"),
      ref: "b-verifying",
      project: "p-app",
    });
    expect(items[0]!.actions).toEqual([
      { key: "stop-again", label: "Stop again", primary: true },
      { key: "open", label: "Open task" },
    ]);
  });

  it("says 'A task' for a stopped task with no name, never its id, and keeps the item's own line", () => {
    const [one] = couldNotStopItems({ items: [stuckItem({ name: "", engine: null, model: null, reason: null })] });
    expect(one).toMatchObject({ title: A_TASK, from: A_TASK, cost: WORKER_MAY_RUN });
    expect(one).not.toHaveProperty("engine");
  });

  it("a question is a Questions row with the service's own line, its task and Open thread alone", () => {
    const items = questionItems({ items: [questionItem({ thread_id: "t-lead" }), questionItem({ id: "task-q2", reason: "  ", name: null, thread_id: null }), questionItem({ id: "task-other", kind: "could_not_stop" })] });
    expect(items).toHaveLength(2);
    expect(items[0]).toMatchObject({
      id: "question:task-q",
      kind: "questions",
      title: "Asked you a question",
      risk: null,
      undo: null,
      from: "Pick the redirect target",
      cost: "Which target wins when both next and returnTo are set?",
      since: Date.parse("2026-11-07T14:02:00Z"),
      ref: "t-lead",
      thread: "t-lead",
      project: "p-app",
    });
    expect(items[0]!.actions).toEqual([{ key: "open-thread", label: "Open thread", primary: true }]);
    expect(items[1]).toMatchObject({ id: "question:task-q2", from: A_TASK, cost: QUESTION_WAITING, since: Date.parse("2026-11-07T14:02:00Z"), ref: "task-q2", project: "p-app" });
    expect(items[1]!.actions).toEqual([]);
    expect(items[1]).not.toHaveProperty("thread");
  });

  it("a wait the checks could not decide is titled for what it is and keeps the row's service line and Open thread", () => {
    const sentence = "No check this version can run decided the task, so a person decides.";
    const [one] = questionItems({ items: [questionItem({ thread_id: "t-lead", reason: sentence, question: sentence, checks_undecided: true })] });
    expect(one).toMatchObject({ id: "question:task-q", kind: "questions", title: "Needs your decision", cost: sentence, ref: "t-lead" });
    expect(one!.actions).toEqual([{ key: "open-thread", label: "Open thread", primary: true }]);
    // Absent or false (an older service, or a real question) keeps the question's title.
    expect(questionItems({ items: [questionItem({ checks_undecided: false })] })[0]?.title).toBe("Asked you a question");
    expect(questionItems({ items: [questionItem({})] })[0]?.title).toBe("Asked you a question");
  });

  it("drops the question's project, thread and action when the item names neither", () => {
    const [one] = questionItems({ items: [questionItem({ project_id: null, thread_id: null })] });
    expect(one).not.toHaveProperty("project");
    expect(one).not.toHaveProperty("thread");
    expect(one?.ref).toBe("task-q");
    expect(one?.actions).toEqual([]);
  });

  it("questions count in the Questions chip", () => {
    const items = questionItems({ items: [questionItem({ thread_id: "t-1" }), questionItem({ id: "task-q2", thread_id: "t-2" })] });
    expect(viewOf(items).filters).toEqual([{ kind: "questions", label: "Questions", count: 2 }]);
  });

  it("a crew_ask question carries questionId, workerRole, distinct id per question, and full question text", () => {
    const q1 = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    const q2 = "sha256:2222222222222222222222222222222222222222222222222222222222222222";
    const longQuestion = "Which redirect allow-list should we use? ".repeat(6).trim();
    const items = questionItems({
      items: [
        questionItem({
          id: "task-ask",
          thread_id: "t-lead",
          question_id: q1,
          worker_role: "worker-3cda9f10",
          question: longQuestion,
          reason: longQuestion.slice(0, 160),
        }),
        questionItem({
          id: "task-ask",
          thread_id: null,
          name: null,
          question_id: q2,
          worker_role: "reviewer-89ab1234",
          question: "Second question?",
          reason: "Second question?",
        }),
      ],
    });
    expect(items).toHaveLength(2);
    expect(items[0]).toMatchObject({
      id: `question:task-ask:${q1}`,
      kind: "questions",
      from: "Builder · Pick the redirect target",
      cost: longQuestion,
      questionId: q1,
      workerRole: "Builder",
      actions: [{ key: "open-thread", label: "Open thread" }],
    });
    expect(items[0]?.actions[0]?.primary).toBeUndefined();
    expect(items[1]).toMatchObject({
      id: `question:task-ask:${q2}`,
      from: "Reviewer",
      cost: "Second question?",
      questionId: q2,
      workerRole: "Reviewer",
      actions: [],
    });
  });

  it("a daily-cap stop shows the core's reason verbatim and says to wait for the reset; the lifetime stop keeps its words", () => {
    const why = "Engine alpha reached this crew's daily budget: 3 of its 2 turns today. The budget resets at 2026-11-20T00:00:00+11:00.";
    const unreadable = "The crew's daily budget could not be read, so the run stopped instead of going on.";
    const notUpdated = "The crew's daily budget could not be updated, so the run stopped instead of going on.";
    const items = backgroundItems([{ crew, runs: [
      bgRun({ id: "d1", stop_reason: "budget", review_reason: why }),
      bgRun({ id: "d2", stop_reason: "budget", review_reason: unreadable }),
      bgRun({ id: "d3", stop_reason: "budget", review_reason: notUpdated }),
      bgRun({ id: "l1", stop_reason: "budget", review_reason: "The run reached its budget and stopped." }),
    ] }]);
    expect(items.map((one) => [one.id, one.title, one.cost, one.hint])).toEqual([
      ["background:d1", "Paused: budget reached", why, "This run stays stopped. New runs can start after the daily reset: 2026-11-20T00:00:00+11:00. The budget is fixed at creation."],
      ["background:d2", "Paused: budget reached", unreadable, "No reset time: the daily budget could not be read or updated, so this is not a wait for the reset. Open the run to review it."],
      ["background:d3", "Paused: budget reached", notUpdated, "No reset time: the daily budget could not be read or updated, so this is not a wait for the reset. Open the run to review it."],
      ["background:l1", "Paused: budget reached", "The run stopped at its budget. The budget cannot be changed; turn the crew off, or create a new crew with a bigger budget.", undefined],
    ]);
  });

  it("an area the breaker demoted under a Full ceiling is one autonomy row in the design's words", () => {
    const row: AutopilotAreaRow = {
      area: "web/auth", area_key: "web/auth", ceiling: "full", now: "on", state: "demoted",
      line: "Lowered after 2 of 9 merges were reverted in 14 days.", since: 1_000,
      record: { merges: 9, reverts: 2, window_days: 14 },
    };
    const items = autonomyItems([row], "p-app");
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({
      id: "autonomy:p-app:web/auth:1000", kind: "autonomy", ref: "web/auth", risk: null, undo: null, since: 1_000_000,
      title: "web/auth moved from Full to On: 2 reverts in 14 days. Review or override.",
      from: "Autopilot by area · circuit breaker · 9 merges in the window",
      cost: "Nothing is blocked. A High risk diff in web/auth now waits for you at the merge gate; Low and Medium still merge by themselves. Dismiss is remembered on this browser.",
    });
    expect(items[0]!.actions).toEqual([
      { key: "review", label: "Review", primary: true },
      { key: "override", label: "Override…" },
      { key: "dismiss", label: "Dismiss" },
    ]);
  });

  it("only a demotion under a Full ceiling is a row: recovering, criteria-met, a lower ceiling, a person's choice and untripped areas are not", () => {
    const row = (over: Partial<AutopilotAreaRow>): AutopilotAreaRow => ({
      area: "web/auth", area_key: "web/auth", ceiling: "full", now: "on", state: "demoted", since: 1_000,
      line: "Lowered after 2 of 9 merges were reverted in 14 days.",
      record: { merges: 9, reverts: 2, window_days: 14 }, ...over,
    });
    expect(autonomyItems([
      row({ state: "recovering", recovery: { clean_days: 7, days_needed: 14, merges: 3, merges_needed: 5 } }),
      row({ state: "criteria_met", recovery: { clean_days: 14, days_needed: 14, merges: 6, merges_needed: 5 } }),
      row({ state: "ceiling_lower", ceiling: "off", now: "off" }),
      row({ state: "overridden", now: "off", override: { choice: "off", at: 5 } }),
      row({ state: "follows", now: "full", since: undefined }),
      row({ state: "not_enough_data", now: "full", since: undefined }),
    ], "p-app")).toEqual([]);
  });

  it("a demotion that left the area Off is not a row: the line's High-waits, Low-and-Medium-merge copy is true only at On", () => {
    const off: AutopilotAreaRow = {
      area: "web/auth", area_key: "web/auth", ceiling: "full", now: "off", state: "demoted", since: 1_000,
      line: "Lowered after 5 of 9 merges were reverted in 14 days.", record: { merges: 9, reverts: 5, window_days: 14 },
    };
    expect(autonomyItems([off], "p-app")).toEqual([]);
    expect(autonomyItems([{ ...off, now: "on" }], "p-app")).toHaveLength(1);
  });

  it("the id names the repository, so the same area and trip in two repositories are two rows", () => {
    const row: AutopilotAreaRow = {
      area: "web/auth", area_key: "web/auth", ceiling: "full", now: "on", state: "demoted", since: 1_000,
      line: "x", record: { merges: 9, reverts: 2, window_days: 14 },
    };
    expect(autonomyItems([row], "p-a")[0]!.id).not.toBe(autonomyItems([row], "p-b")[0]!.id);
  });

  it("nothing in, nothing out", () => {
    expect([...heldItems([], NOW), ...stopItems([], limits), ...mainItems([]), ...backgroundItems([]), ...questionItems({ items: [] })]).toEqual([]);
    expect(rank([])).toEqual([]);
    expect(viewOf([])).toEqual({ items: [], filters: [] });
  });
});

const make = (id: string, over: Partial<NeedsItem>): NeedsItem => ({ id, kind: "approval", title: id, risk: null, undo: null, from: "", cost: null, since: null, actions: [], ref: id, ...over });

describe("ranking", () => {
  it("puts a stated risk first (High, Medium, Low), then the items without one, each oldest first, an unknown time last", () => {
    const ranked = rank([
      make("unknown-new", { since: 300 }),
      make("low", { risk: "low", since: 1 }),
      make("unknown-old", { since: 100 }),
      make("high", { risk: "high", since: 500 }),
      make("medium", { risk: "medium", since: 5 }),
      make("no-time", {}),
    ]);
    expect(ranked.map((one) => one.id)).toEqual(["high", "medium", "low", "unknown-old", "unknown-new", "no-time"]);
  });

  it("breaks a full tie by id so the order never moves between reads", () => {
    expect(rank([make("b", { since: 1 }), make("a", { since: 1 })]).map((one) => one.id)).toEqual(["a", "b"]);
  });

  it("adds nothing to an item: no row is marked by its place in the list", () => {
    expect(rank([make("a", { since: 1 }), make("b", { since: 2 })]).map((one) => Object.keys(one).sort())).toEqual([Object.keys(make("a", {})).sort(), Object.keys(make("b", {})).sort()]);
  });

  it("does not change the items it was given", () => {
    const list = [make("b", {}), make("a", {})];
    rank(list);
    expect(list.map((one) => one.id)).toEqual(["b", "a"]);
  });
});

describe("ranking", () => {
  it("ranks an autonomy row below every item that waits on the person, whatever its age (needsyou-demoted)", () => {
    const ranked = rank([
      make("auto", { kind: "autonomy", since: 1 }),
      make("hold", { kind: "approval", since: 500 }),
      make("stop", { kind: "stopped", since: 400 }),
      make("main", { kind: "main", risk: "high", since: 300 }),
    ]);
    expect(ranked.map((one) => one.id)).toEqual(["main", "stop", "hold", "auto"]);
  });
});

describe("filters", () => {
  it("lists one chip for each kind that has an item, in the designs' order, with its count", () => {
    const items = [make("1", { kind: "main" }), make("2", { kind: "approval" }), make("3", { kind: "approval" }), make("4", { kind: "stopped" }), make("5", { kind: "background" })];
    expect(viewOf(items).filters).toEqual([
      { kind: "approval", label: "Approvals", count: 2 },
      { kind: "main", label: "Main", count: 1 },
      { kind: "stopped", label: "Stops", count: 1 },
      { kind: "background", label: "Background", count: 1 },
    ]);
    expect(only(items, "approval")).toHaveLength(2);
    expect(only(items, "all")).toHaveLength(5);
  });
});

describe("a merge that landed and waits for the person's review (merge_waiting)", () => {
  const wait = (over: Partial<NeedsYouItem> = {}): NeedsYouItem => ({
    id: "task-merge",
    kind: "merge_waiting",
    project_id: "p-app",
    crew_id: "crew-app",
    since: "2026-11-07T14:40:00Z",
    dismissible: false,
    reason: "A merge needs your decision.",
    question_hidden: false,
    ...over,
  });

  it("is a Merges row named by the Review queue's own merge, with the design's line and Open in Activity alone", () => {
    const row = mergeWaitItems({ items: [wait()] }, [review({ task_id: "task-merge", candidate: "crew/next-redirect", risk: "medium", needs_person: null })]);
    expect(row).toHaveLength(1);
    expect(row[0]).toMatchObject({
      id: "merge-wait:task-merge",
      kind: "merge",
      title: "crew/next-redirect",
      cost: MERGE_WAITING,
      ref: "task-merge",
      serviceKind: "merge_waiting",
      serviceId: "task-merge",
      dismissible: false,
      project: "p-app",
      // The queue's own risk is the row's risk, so the Inbox ranks the merge by what the queue states.
      risk: "medium",
      actions: [{ key: "open-review", label: "Open in Activity", primary: true }],
    });
    // The risk word the frame draws on the row's own line; the field's item carries no name, engine or model.
    expect(row[0]!.from).toBe("Medium risk");
  });

  it("names the engine and model the queue read carries beside the risk", () => {
    const row = mergeWaitItems({ items: [wait()] }, [review({ task_id: "task-merge", candidate: "crew/next-redirect", engine: "claude", model: "Sonnet 5.5", risk: "high" })]);
    expect(row[0]!.from).toBe("claude · Sonnet 5.5 · High risk");
    expect(row[0]!.risk).toBe("high");
  });

  it("ranks the merge by the risk the queue states, ahead of a row that states none", () => {
    const row = mergeWaitItems({ items: [wait()] }, [review({ task_id: "task-merge", risk: "high" })])[0]!;
    expect(rank([make("unstated", {}), row]).map((one) => one.id)).toEqual([row.id, "unstated"]);
  });

  it("says 'A merge' when the queue does not list the merge and the item has no name, so the row still opens the Review queue", () => {
    const row = mergeWaitItems({ items: [wait()] }, []);
    expect(row[0]).toMatchObject({ title: A_MERGE, from: A_TASK, cost: MERGE_WAITING, risk: null });
  });

  it("draws nothing for another kind, and never the field's own reason as the row's line", () => {
    expect(mergeWaitItems({ items: [wait({ kind: "merge_gate_waiting" })] }, [])).toEqual([]);
    expect(mergeWaitItems({ items: [wait()] }, [])[0]!.cost).toBe(MERGE_WAITING);
  });
});


// needs-you-titles: no row ever shows a raw id, whatever the service sent (or did not send) as the item's name.
describe("no row title or line is a raw id", () => {
  const RAW = /sha256:|^Task /;
  const id = "sha256:3cda9f10c2aa";
  const item = (kind: NeedsYouItem["kind"], over: Partial<NeedsYouItem> = {}): NeedsYouItem => ({ id, kind, project_id: "p", crew_id: "c", since: "2026-11-07T14:40:00Z", dismissible: false, question_hidden: false, ...over });
  const rowsOf = (over: Partial<NeedsYouItem>): NeedsItem[] => {
    const kinds = ["could_not_stop", "merge_gate_waiting", "manual_check", "merge_waiting", "worker_stopped_twice", "task_needs_person", "tripwire_stop"] as const;
    const read = { items: kinds.map((kind) => item(kind, over)) };
    const limits = { inARow: 3, inARun: 20 };
    return [
      ...couldNotStopItems(read), ...mergeGateItems(read), ...manualCheckItems(read), ...mergeWaitItems(read, []), ...workerStoppedTwiceItems(read), ...questionItems(read),
      ...tripwireItems(read, [], limits),
      ...couldNotStartItems([{ id, name: over.name ?? "", kind: "implement", owner: "Lead", state: "needs_person", updated_at: "2026-11-07T14:00:00Z", could_not_start: true, can_cancel: true, can_rerun: false, can_reassign: true }]),
    ];
  };

  it("when the service sent no name, a neutral phrase stands in and the id stays in the ref", () => {
    for (const over of [{}, { name: null }, { name: "" }, { name: "   " }, { name: id }]) {
      const rows = rowsOf(over);
      expect(rows).toHaveLength(8);
      for (const row of rows) {
        expect(row.title, row.id).not.toMatch(RAW);
        expect(row.from, row.id).not.toMatch(RAW);
        expect(row.cost ?? "", row.id).not.toMatch(/sha256:/);
      }
    }
    expect(rowsOf({}).filter((row) => row.kind === "merge").map((row) => row.title)).toEqual([A_MERGE, A_MERGE]);
  });

  it("when the service sent a name, that name is the title or the line, whole", () => {
    const rows = rowsOf({ name: "Rotate the signing key" });
    expect(rows.filter((row) => row.title === "Rotate the signing key").length).toBe(5);
    expect(rows.filter((row) => row.from === "Rotate the signing key").length).toBe(4);
    for (const row of rows) expect(`${row.title} ${row.from}`).not.toMatch(/sha256:/);
  });

  it("scrubs raw worker, crew, and task IDs from title and from across inbox builders", () => {
    const bg = backgroundItems([{ crew: { id: "crew-99aa11bb", name: "crew-99aa11bb", reviews_waiting: 1 } as BackgroundCrew, runs: [bgRun()] }]);
    const watches = watchItems({
      items: [{ id: "w-1", kind: "watch_failing", project_id: "p", crew_id: "crew-88bb22cc", since: "2026-11-07T14:02:00Z", dismissible: false, reason: "Failing.", question_hidden: false }],
      names: { "crew-88bb22cc": "crew-88bb22cc" },
    });
    const stuck = couldNotStopItems({ items: [stuckItem({ name: "task-77cc33dd", engine: "worker-1122aabb", model: null })] });
    for (const row of [...bg, ...watches, ...stuck]) {
      expect(row.title).not.toMatch(/(?:crew|task|worker)-[0-9a-f]{4,}/i);
      expect(row.from).not.toMatch(/(?:crew|task|worker)-[0-9a-f]{4,}/i);
    }
  });
});

it("assembles bounded repair proposals as a visible, filterable Inbox kind", () => {
  const items = repairProposalItems({ items: [{
    id: "prop-1", kind: "repair_proposal", project_id: "p", since: "2026-11-07T14:40:00Z", dismissible: false,
    reason: "bounded repair proposal authorized; independent review required before restoration.",
    name: "New format not checked", question_hidden: false,
  }] });
  expect(items).toHaveLength(1);
  expect(items[0]).toMatchObject({
    id: "repair:prop-1", kind: "repair", title: "New format not checked", from: "Feature health",
    project: "p", ref: "prop-1", serviceKind: "repair_proposal", serviceId: "prop-1",
    actions: [{ key: "open", label: "View feature health", primary: true }],
  });
  expect(viewOf(items).filters).toEqual([{ kind: "repair", label: "Repairs", count: 1 }]);
  expect(only(items, "repair")).toHaveLength(1);
});

it("scopes known decisions, includes service-wide requests and counts each ID once", () => {
  const items = [
    make("a", { project: "other" }), make("a", { project: "mine" }),
    make("thread", { thread: "t" }), make("global", {}), make("global", {}),
  ];
  expect(projectInbox(items, "mine", () => "other").map((item) => item.id)).toEqual(["a", "global"]);
  expect(projectInbox(items, "other", () => "other").map((item) => item.id)).toEqual(["a", "thread", "global"]);
});
