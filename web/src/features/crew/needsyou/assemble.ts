// Assembles the Needs you inbox from the routes that exist: held commands, stops, the after-merge Review queue and the
// background runs waiting for review. Pure: the same reads give the same rows, in the same order.
import type { AutopilotAreaRow } from "../../../generated/AutopilotAreaRow";
import type { AutopilotLogRow } from "../../../generated/AutopilotLogRow";
import type { AutopilotSecondEngineNotice } from "../../../generated/AutopilotSecondEngineNotice";
import type { AutopilotReviewItem } from "../../../generated/AutopilotReviewItem";
import type { BackgroundCrew } from "../../../generated/BackgroundCrew";
import type { BackgroundRun } from "../../../generated/BackgroundRun";
import type { FlowCard } from "../../../generated/FlowCard";
import { modeName, plural } from "../autopilot/approvals/areas";
import { stopOf } from "../autopilot/approvals/ledger";
import type { ApprovalRow, Risk } from "../autopilot/approvals/model";
import type { NeedsYouItem } from "../../../generated/NeedsYouItem";
import { SECRET_WHY, type TerminalWait } from "../../../product/state/terminalWaits";
import { whenLong } from "../autopilot/approvals/when";
import { diskLowOf, diskSentence, NO_WORKER_RAN } from "../tool";
import { KIND_FILTER, NEEDS_KINDS, NO_CHIP, type NeedsItem, type NeedsKind, type NeedsView } from "./model";

const time = (text: string | null | undefined) => {
  const at = text ? Date.parse(text) : Number.NaN;
  return Number.isNaN(at) ? null : at;
};

/** The service's own kind, id and dismissible flag a shared-read row keeps, so its Dismiss can address the route. */
const shared = (item: NeedsYouItem) => ({ serviceKind: item.kind, serviceId: item.id, dismissible: item.dismissible });

/** What a row says when the service sent no name for its task or merge. A raw id is never a title: ids stay in `ref` and `serviceId`. */
export const A_TASK = "A task";
export const A_MERGE = "A merge";

/** A merge's candidate when it is words (a branch name), never when it is an id or a commit hash. */
const readable = (text?: string | null): string | null => {
  const t = text?.trim();
  return t && !/^sha256:/.test(t) && !/^[0-9a-f]{40,64}$/i.test(t) ? t : null;
};

/** An item's own title, trimmed; null when the service sent none or only an id. */
const nameOf = (item: { name?: string | null; id: string }): string | null => {
  const name = item.name?.trim();
  return name && name !== item.id && !/^sha256:/.test(name) ? name : null;
};

/** Existing approval-one-vendor frame, pinned to design Git a582a9ba4fb9.
 * Ordinary notices have Sign in and Dismiss; guarded-command authority is separate. */
export function secondEngineItems(notices: AutopilotSecondEngineNotice[]): NeedsItem[] {
  return notices.map((notice) => ({
    id: `second-engine:${notice.id}`, kind: "denied", title: `Sign in to a second engine to allow: ${notice.target}`,
    risk: null, undo: null, from: A_TASK, since: time(notice.at),
    cost: "The worker is told to take another approach, and the rest of the crew carries on.",
    actions: [{ key: "sign-in", label: "Sign in to a second engine", primary: true }, { key: "dismiss", label: "Dismiss" }],
    ref: String(notice.id),
  }));
}

/** A held command that still waits for the person. A decided, expired or dismissed one is not an item. */
export function heldItems(rows: ApprovalRow[], now: number): NeedsItem[] {
  return rows.flatMap((row) => {
    const held = row.held;
    if (!held || held.state !== "held") return [];
    return [
      {
        id: `held:${held.id}`,
        kind: "approval" as const,
        title: row.title,
        risk: null,
        undo: null,
        from: A_TASK,
        cost: null,
        since: row.at ? (time(row.at) ?? now) : null,
        actions: [
          { key: "approve" as const, label: "Approve", primary: true },
          { key: "deny" as const, label: "Deny" },
        ],
        ref: held.id,
      },
    ];
  });
}

/** What the card says when the service gave no reason. */
export const NEVER_RAN = "The worker never ran.";

/**
 * A could-not-start card with the refusal's structured fields, when the service sends them: the
 * `CrewError`'s code and the two numbers (never a path). A card without them is an older answer and
 * keeps the reason it carries.
 */
export type CouldNotStartCard = FlowCard & {
  code?: string | null;
  free_bytes?: number | null;
  floor_gb?: number | null;
};

/**
 * Tasks refused at their start, from the Needs you column of each crew's board. Not an approval: nothing is asked of the person but
 * to retry the task on another engine or dismiss it, so the item has no Approve or Deny. The reason is the service's own redacted
 * text, drawn as text. A `disk_low` refusal is read from its code and numbers, never from that sentence: it writes the disk
 * sentence, says what did not happen, and offers Dismiss only (another engine writes to the same disk).
 */
export function couldNotStartItems(cards: CouldNotStartCard[]): NeedsItem[] {
  return cards
    .filter((card) => card.could_not_start)
    .map((card) => {
      const lowDisk = diskLowOf(card);
      return {
        id: `task:${card.id}`,
        kind: "could_not_start" as const,
        // The task's name: the narrow card's title (its kind label says "Could not start"). The wide row keeps the drawn frame's "Could not start" in bold (NeedsRow).
        title: nameOf(card) ?? A_TASK,
        risk: null,
        undo: null,
        from: `${nameOf(card) ?? A_TASK}${card.engine ? ` · ${card.engine}` : ""}`,
        cost: lowDisk ? diskSentence(lowDisk.free_bytes, lowDisk.floor_gb) : (card.reason?.trim() || NEVER_RAN),
        hint: lowDisk ? NO_WORKER_RAN : undefined,
        since: time(card.updated_at),
        engine: card.engine ?? undefined,
        actions: lowDisk
          ? [{ key: "dismiss" as const, label: "Dismiss" }]
          : [{ key: "retry" as const, label: "Retry on another engine", primary: true }, { key: "dismiss" as const, label: "Dismiss" }],
        ref: card.id,
        // The field's own item for this task has the task's id; its Dismiss asks the service.
        serviceKind: "could_not_start" as const,
        serviceId: card.id,
        dismissible: true,
      };
    });
}

/** The sentence of the design when the service's item carries no line of its own. */
export const WORKER_MAY_RUN = "Its worker may still be running. Stop it again.";

/**
 * Tasks whose last cancel attempt could not stop their worker (kc2-close-lead-could-not-stop). The item carries the task's name,
 * engine and model, so the row is built without a board read; an item with no name is named by its id. The line is the service's own,
 * or the design's when it sends none. Not dismissible: only stopping the task again clears it, and that never restarts the task.
 */
export function couldNotStopItems(read: { items: NeedsYouItem[] }): NeedsItem[] {
  return read.items
    .filter((item) => item.kind === "could_not_stop")
    .map((item) => {
      const name = nameOf(item) ?? A_TASK;
      const engine = [item.engine, item.model].filter(Boolean).join(" · ");
      return {
        id: `stuck:${item.id}`,
        kind: "could_not_stop" as const,
        title: name,
        risk: null,
        undo: null,
        from: engine || A_TASK,
        cost: item.reason?.trim() || WORKER_MAY_RUN,
        since: time(item.since),
        ...(item.engine ? { engine: item.engine } : {}),
        ...shared(item),
        actions: [{ key: "stop-again" as const, label: "Stop again", primary: true }, { key: "open" as const, label: "Open task" }],
        ref: item.id,
        ...(item.project_id ? { project: item.project_id } : {}),
      };
    });
}

/** The service's own sentence for a merge held at the gate, when its item carries none. */
export const MERGE_GATE = "A merge waits for your release.";

/**
 * A merge the merge queue holds for the person before it lands (`merge_gate_waiting`, needs-one-source-inbox and
 * needs-one-source-merge-gate-waiting): a Merges row with the service's own line. Not dismissible: the queue answers it, and a
 * release drops the item. "Open the merge" goes to the task's Flow line, where its Merge cell says Needs you (no Merge queue tab
 * exists yet).
 */
export function mergeGateItems(read: { items: NeedsYouItem[] }): NeedsItem[] {
  return read.items
    .filter((item) => item.kind === "merge_gate_waiting")
    .map((item) => {
      const engine = [item.engine, item.model].filter(Boolean).join(" · ");
      return {
        id: `merge-gate:${item.id}`,
        kind: "merge" as const,
        title: nameOf(item) ?? A_MERGE,
        risk: null,
        undo: null,
        from: engine || A_TASK,
        cost: item.reason?.trim() || MERGE_GATE,
        since: time(item.since),
        ...(item.engine ? { engine: item.engine } : {}),
        ...shared(item),
        actions: [{ key: "open-merge" as const, label: "Open the merge", primary: true }],
        ref: item.id,
        ...(item.project_id ? { project: item.project_id } : {}),
      };
    });
}

/** The service's own sentence for a manual check, when its item carries none. */
export const MANUAL_CHECK = "A check only a person can make is waiting.";

/**
 * A task whose worker is held on a check only a person can make (`manual_check`, needs-one-source-inbox-manual-check): one task row
 * with the task's name, its id and the item's own scrubbed reason. Open the check goes to the task page, where the person passes
 * or fails the check; it writes nothing. Not dismissible: the wait ends when the check is decided. No chip, no waiting time, risk or path.
 */
export function manualCheckItems(read: { items: NeedsYouItem[] }): NeedsItem[] {
  return read.items
    .filter((item) => item.kind === "manual_check")
    .map((item) => ({
      id: `manual-check:${item.id}`,
      kind: "manual_check" as const,
      title: nameOf(item) ?? A_TASK,
      risk: null,
      undo: null,
      from: A_TASK,
      cost: item.reason?.trim() || MANUAL_CHECK,
      since: null,
      ...shared(item),
      actions: [{ key: "open-check" as const, label: "Open the check", primary: true }],
      ref: item.id,
      ...(item.project_id ? { project: item.project_id } : {}),
    }));
}

/** How long a terminal has been silent, in the frames' words: "38 s", "1 min", "2 h". */
export function silenceWords(ms: number): string {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds} s`;
  const minutes = Math.round(seconds / 60);
  return minutes < 60 ? `${minutes} min` : `${Math.round(minutes / 60)} h`;
}

/**
 * An engine console that stopped and waits for the person (`attention-inbox`, `attention-inbox-secret`; docs/cli-agent-attention.md).
 * One row per terminal. The title says what the engine wants, the line under it is "Thread · terminal", and the cost line is the
 * terminal's own last line as plain text with how long it has been silent. A secret shows only the prompt's label and the sentence
 * that says where to type it. Open terminal goes to the thread and brings the terminal forward and writes nothing; Dismiss hides the
 * row on this device only. There is no Answer here: answering stays in the thread. No chip, no risk, no path.
 */
export function terminalAttentionItems(waits: readonly TerminalWait[], threadTitle: (threadId: string) => string, now: number): NeedsItem[] {
  return waits.map((wait) => {
    const what = wait.kind === "secret" ? "asked for a password" : wait.kind === "yes_no" ? "is waiting for yes or no" : "is waiting for an answer";
    const tail = wait.kind === "secret" ? SECRET_WHY : `It stopped printing ${silenceWords(now - wait.since)} ago`;
    return {
      id: `terminal:${wait.id}`,
      kind: "terminal_attention" as const,
      title: `${wait.engine} ${what}`,
      risk: null,
      undo: null,
      from: `${threadTitle(wait.threadId).trim() || "Thread"} · terminal “${wait.terminalTitle}”`,
      cost: [wait.line, tail].filter((part) => part !== "").join(" · "),
      since: wait.since,
      actions: [
        { key: "open-terminal" as const, label: "Open terminal", primary: true },
        { key: "dismiss" as const, label: "Dismiss" },
      ],
      ref: wait.terminalId,
      thread: wait.threadId,
      engine: wait.engine,
    };
  });
}

/** The risk word the Inbox's own rows carry when a read names one, as the frames draw it ("Medium risk"). */
const RISK_WORDS: Record<string, string> = { high: "High risk", medium: "Medium risk", low: "Low risk" };

/** The design's line for a merge that landed and waits for the person's review, the board's one needs-you line for the same wait. */
export const MERGE_WAITING = "The merge waits for you";

/** The words of a break the crew was not certain enough to revert (the Main row's title and line), also said by the merge's own row. */
const MAIN_BROKE = "Main broke and the cause isn’t certain";
const MAIN_KEPT = "Nothing has been reverted. Main stays as it is until you choose.";

/**
 * A merge that landed and waits for the person's review (`merge_waiting`, needs-one-source-inbox's row 3): a Merges row whose one
 * action opens the Review queue, where that waiting review is answered. The field names the wait and its task id; the merge itself
 * (the branch it came from, its engine, model and risk) is named by the Review queue read this inbox already makes, because the field
 * carries ids only. A merge that read does not list, or a queue read that failed, keeps its task id as the title and still opens the
 * queue. The row is not dismissible: answering the review drops it.
 */
export function mergeWaitItems(read: { items: NeedsYouItem[] }, queue: AutopilotReviewItem[]): NeedsItem[] {
  return read.items
    .filter((item) => item.kind === "merge_waiting")
    .map((item) => {
      const merge = queue.find((one) => one.task_id === item.id);
      // The queue's own risk is the row's risk, so a high-risk merge ranks ahead of a low-risk row instead of beside the
      // rows that state none. Only a word this inbox draws counts; an unknown one stays null, as a missing queue entry does.
      const risk: NeedsItem["risk"] = merge?.risk && RISK_WORDS[merge.risk] ? merge.risk : null;
      // The watch found main broken and the crew was not certain of the cause: the one row says so, in the words the Main row had.
      const broken = merge?.needs_person != null && merge.needs_person !== "";
      const named = [merge?.engine, merge?.model, risk ? RISK_WORDS[risk] : null].filter(Boolean).join(" · ");
      return {
        id: `merge-wait:${item.id}`,
        kind: "merge" as const,
        title: nameOf(item) ?? readable(merge?.candidate) ?? A_MERGE,
        risk,
        undo: null,
        from: named || A_TASK,
        cost: broken ? `${MERGE_WAITING}. ${MAIN_BROKE}. ${MAIN_KEPT}` : MERGE_WAITING,
        since: time(item.since),
        ...(merge?.engine ? { engine: merge.engine } : {}),
        ...shared(item),
        actions: [{ key: "open-review" as const, label: "Open in the Review queue", primary: true }],
        ref: item.id,
        ...(item.project_id ? { project: item.project_id } : {}),
      };
    });
}

/** The design's words for a Stops row's Dismiss: the stop from the stops read hides here; a shared stopped-twice row asks the service. */
export const STOP_HINT = "Dismiss hides this stop on this device.";

/** The sentence of the design when the service's worker-stopped-twice item carries no line of its own. */
export const WORKER_STOPPED_TWICE = "The worker’s engine stopped with an error. It had already resumed once, so it did not resume again.";

/**
 * A task whose worker died again after its one resume (kc8-resumed-inbox). It is a Stops row: the service's own line, or the design's
 * when it sends none, and Dismiss alone (the shared read's own dismissal, device-local on the service). The time is part of the id, so
 * a later second stop of another attempt is another row.
 */
export function workerStoppedTwiceItems(read: { items: NeedsYouItem[] }): NeedsItem[] {
  return read.items
    .filter((item) => item.kind === "worker_stopped_twice")
    .map((item) => ({
      id: `twice:${item.id}:${item.since}`,
      kind: "stopped" as const,
      title: "Stopped: its worker stopped twice",
      risk: null,
      undo: null,
      from: nameOf(item) ?? A_TASK,
      cost: item.reason?.trim() || WORKER_STOPPED_TWICE,
      since: time(item.since),
      hint: STOP_HINT,
      ...shared(item),
      actions: [{ key: "dismiss" as const, label: "Dismiss" }],
      ref: item.id,
      ...(item.project_id ? { project: item.project_id } : {}),
    }));
}

/** The title of a wait the checks left to a person (`checks_undecided`): the service's sentence says no check could decide the task, and nobody asked anything. */
export const UNDECIDED_TITLE = "Needs your decision";

/** The title of a worker's question. */
export const QUESTION_TITLE = "Asked you a question";

/** The sentence of the design when the service's question item carries no line of its own. */
export const QUESTION_WAITING = "The worker is waiting for your answer.";

/**
 * A task whose worker asked the person a question (`task_needs_person`), or whose checks could not decide it (`checks_undecided`,
 * titled "Needs your decision" because nothing was asked; it is the same row otherwise). The row shows the service's own redacted question line and
 * opens the lead thread it was asked in, when the task has one. Nothing in the app answers from the Inbox, so there is no Answer;
 * the service clears the item when the question is answered, so there is no Dismiss either. A task with no lead thread has nowhere
 * to open and keeps no actions.
 */
export function questionItems(read: { items: NeedsYouItem[] }): NeedsItem[] {
  return read.items
    .filter((item) => item.kind === "task_needs_person")
    .map((item) => ({
      id: `question:${item.id}`,
      kind: "questions" as const,
      title: item.checks_undecided ? UNDECIDED_TITLE : QUESTION_TITLE,
      risk: null,
      undo: null,
      from: nameOf(item) ?? A_TASK,
      cost: item.reason?.trim() || QUESTION_WAITING,
      since: time(item.since),
      ...shared(item),
      actions: item.thread_id ? [{ key: "open-thread" as const, label: "Open thread", primary: true }] : [],
      ref: item.thread_id || item.id,
      ...(item.thread_id ? { thread: item.thread_id } : {}),
      ...(item.project_id ? { project: item.project_id } : {}),
    }));
}

/** The words of a trip wire stop from the stops ledger (`GET /api/crew/stops`). It lists the latest wires and says nothing of an answer, so it makes no row of its own: `tripwireItems` does. */
export function stopItems(recent: AutopilotLogRow[], limits: { inARow: number; inARun: number }): NeedsItem[] {
  return recent
    .filter((row) => row.kind === "tripwire")
    .map((row) => {
      const stop = stopOf(row, limits);
      return {
        // Ledger id, task and time together: an id reused by another service or a reset database is another stop.
        id: `stop:${row.id}:${row.task_id}:${row.at}`,
        kind: "stopped" as const,
        title: stop.reason === "injected_instructions" ? "Stopped · possible injected instructions" : "Stopped · too many denials",
        risk: null,
        undo: null,
        from: A_TASK,
        // The reason in words, as Crew Designs v37 words it.
        cost:
          stop.reason === "injected_instructions"
            ? "A page the worker read contained text that looks like instructions. The task stopped before it ran anything the text asked for."
            : `${stop.denialCount} denials ${stop.inARun ? "in one run" : "in a row"} stopped the task. Nothing else is blocked; the other tasks keep going.`,
        since: time(row.at),
        hint: STOP_HINT,
        actions: [{ key: "open" as const, label: "Open", primary: true }, { key: "dismiss" as const, label: "Dismiss" }],
        ref: row.task_id,
      };
    });
}

/** The service's own sentence for a trip wire stop, when its item carries none. */
export const TRIPWIRE_STOP = "A trip wire stopped the task.";

/**
 * A task a trip wire (or its budget) stopped: one row for each `tripwire_stop` item of the needs-you field, which is the only thing
 * that says a stop waits (a dismissed stop leaves the field, so it leaves the Inbox and the sidebar's count with it). The stops
 * ledger only words a row: when it lists a trip wire for the same task, the row keeps its title and its count of denials
 * (`stopItems`); a stop it does not list (a budget stop writes no ledger row, or the ledger could not be read) keeps the field's own
 * sentence. Dismiss asks the service (`serviceKind`, `serviceId`), never a local hide.
 */
export function tripwireItems(read: { items: NeedsYouItem[] }, recent: AutopilotLogRow[] | undefined, limits: { inARow: number; inARun: number }): NeedsItem[] {
  const worded = recent ? stopItems(recent, limits) : [];
  return read.items
    .filter((item) => item.kind === "tripwire_stop")
    .map((item) => {
      // The latest ledger row of this task.
      const row = worded.filter((one) => one.ref === item.id).reduce<NeedsItem | null>((latest, one) => (latest && (latest.since ?? 0) > (one.since ?? 0) ? latest : one), null);
      const reason = item.reason?.trim() || TRIPWIRE_STOP;
      return {
        id: `stop:${item.id}:${item.since}`,
        kind: "stopped" as const,
        title: row?.title ?? (/budget/i.test(reason) ? "Stopped · budget" : "Stopped"),
        risk: null,
        undo: null,
        from: nameOf(item) ?? A_TASK,
        cost: row?.cost ?? reason,
        since: time(item.since),
        hint: STOP_HINT,
        ...shared(item),
        actions: [{ key: "open" as const, label: "Open", primary: true }, { key: "dismiss" as const, label: "Dismiss" }],
        ref: item.id,
        ...(item.project_id ? { project: item.project_id } : {}),
      };
    });
}

/**
 * Only a break the crew was not certain enough to revert needs the person here. Other merges wait in the Review tab, not in Needs you.
 * A merge the needs-you field already names (`merge_waiting`) is that one row (`mergeWaitItems`, which says the break in words), so
 * the Review queue's read of the same merge draws no second one. Without the field's read (an older service) the Main row stands.
 */
export function mainItems(queue: AutopilotReviewItem[], field?: { items: NeedsYouItem[] }): NeedsItem[] {
  const named = new Set((field?.items ?? []).filter((item) => item.kind === "merge_waiting").map((item) => item.id));
  return queue
    .filter((item) => item.needs_person != null && item.needs_person !== "" && !named.has(item.task_id))
    .map((item) => ({
      id: `main:${item.task_id}`,
      kind: "main" as const,
      title: MAIN_BROKE,
      risk: item.risk as Risk,
      undo: null,
      from: `Watch on main · ${item.merge_commit.slice(0, 7)}`,
      cost: MAIN_KEPT,
      overdue: item.overdue,
      since: item.merged_unix ? item.merged_unix * 1000 : null,
      actions: [{ key: "open" as const, label: "Open", primary: true }],
      ref: item.task_id,
    }));
}

/**
 * A daily-cap stop, told apart from the lifetime budget stop by the core's own sentence: only the daily stops (the cap, or a daily
 * budget that could not be read) say "daily budget". The read has no flag for it, so the sentence is the evidence.
 */
const DAILY_STOP = /daily budget/i;
/** The reset time the core's sentence ends with ("The budget resets at 2026-11-20T00:00:00+11:00."), as read; null when the sentence has none. */
const RESET_AT = /resets at (\S+?)\.?$/;

/** Background runs that wait for the person's review, with the crew each belongs to. */
export function backgroundItems(runs: { crew: BackgroundCrew; runs: BackgroundRun[] }[]): NeedsItem[] {
  return runs.flatMap(({ crew, runs: list }) =>
    list
      .filter((run) => run.review_waiting)
      .map((run) => {
        const reason = run.review_reason?.trim() ?? "";
        const daily = run.stop_reason === "budget" && DAILY_STOP.test(reason);
        const reset = daily ? RESET_AT.exec(reason)?.[1] : undefined;
        return {
          id: `background:${run.id}`,
          kind: "background" as const,
          // A run that spent its budget is paused; any other run waiting on the person needs approval.
          title: run.stop_reason === "budget" ? "Paused: budget reached" : "Needs approval",
          risk: null,
          undo: null,
          from: `Background crew · ${crew.name}`,
          // A daily stop shows the core's sentence as read; the lifetime budget stop keeps the line for a budget that cannot be raised.
          cost: daily
            ? reason
            : run.stop_reason === "budget"
              ? "The run stopped at its budget. The budget cannot be changed; turn the crew off, or create a new crew with a bigger budget."
              : (reason || "A command is held for your approval before the run can go on."),
          // The next step of a daily stop is to wait; the time is the one the sentence carries, never one made up here.
          hint: daily
            ? reset
              ? `This run stays stopped. New runs can start after the daily reset: ${reset}. The budget is fixed at creation.`
              : "No reset time: the daily budget could not be read or updated, so this is not a wait for the reset. Open the run to review it."
            : undefined,
          since: time(run.ended_at ?? run.updated_at),
          actions: [{ key: "open" as const, label: "Open", primary: true }],
          ref: crew.id,
        };
      }),
  );
}

/** The streak a could-not-run reason opens with ("3 checks in a row could not run: timed out."), as read; null when it has none. */
const STREAK = /^(\d+) checks? in a row/;

/**
 * The two watch rows of the Needs you read (KC6, watch-needsyou): a watch whose command turned failing and asked for the
 * person, and one whose last three checks in a row could not run. Both settle themselves on a check that runs again, so
 * neither is dismissible; each action opens the watch itself. The core's one redacted line is the reason, and the design's
 * sentence says how it settles. A watch whose crew is not in the list keeps its id's row without a name it cannot learn.
 */
export function watchItems(read: { items: NeedsYouItem[]; names: Record<string, string> }): NeedsItem[] {
  return read.items.map((item) => {
    const name = read.names[item.crew_id ?? item.id] ?? "A watch";
    const reason = item.reason?.trim() || (item.kind === "watch_failing" ? "The watch’s command is failing." : "Checks in a row could not run.");
    const streak = item.kind === "watch_could_not_run" ? STREAK.exec(reason)?.[1] : undefined;
    const failing = item.kind === "watch_failing";
    return {
      id: `watch:${item.id}`,
      kind: "background" as const,
      title: failing ? `Watch failing: ${name}` : `Watch could not run: ${name}`,
      risk: null,
      undo: null,
      // `since` is the latest check (the service's row time), not the streak's first error: only a "one row since" claim is true.
      from: failing
        ? `Watch · ${name} · turned failing ${whenLong(item.since)}`
        : `Watch · ${name} · ${streak ? `${streak} checks in a row · one row since` : "one row since"} ${whenLong(item.since)}`,
      cost: failing
        ? `${reason} This is raised once for this change and is meant not to repeat while the check keeps failing. It resolves itself when a check passes.`
        : `${reason} One row for the whole stretch: it is updated at each later check, not repeated, and it resolves itself when a check passes.`,
      since: time(item.since),
      ...shared(item),
      actions: [{ key: "open" as const, label: "Open", primary: true }],
      ref: item.crew_id ?? item.id,
      ...(item.project_id ? { project: item.project_id } : {}),
    };
  });
}

const RISK_RANK: Record<Risk, number> = { high: 0, medium: 1, low: 2 };

/** The kinds that ask nothing of the person (needsyou-demoted: a demotion blocks nothing), ranked below every waiting item. */
const BLOCKS_NOTHING: ReadonlySet<NeedsKind> = new Set(["autonomy"]);

/**
 * An area the circuit breaker demoted, as the Needs you inbox's one line (Crew Designs: needsyou-demoted). The route's record is the
 * trip's own numbers, so the line names them. Only a demotion under a Full ceiling is a row: a recovering or criteria-met area is not a
 * new tell (the areas page keeps showing it, and its served record is the recovery, not the trip), a ceiling below Full means the
 * demotion changed nothing, and the inbox never re-tells an area that follows its ceiling. Only a demotion to On is a row, since the
 * line says a High risk diff waits while Low and Medium still merge; an area the breaker took to Off says something else.
 */
export function autonomyItems(rows: AutopilotAreaRow[], project: string): NeedsItem[] {
  return rows
    .filter((row) => row.state === "demoted" && row.ceiling === "full" && row.now === "on")
    .map((row) => ({
      // The repository and the trip time are part of the id, like a stop's: a new trip after a dismissal is a new row, and another
      // repository's area of the same name is another row.
      id: `autonomy:${project}:${row.area_key}:${row.since ?? ""}`,
      kind: "autonomy" as const,
      title: `${row.area} moved from ${modeName(row.ceiling)} to ${modeName(row.now)}: ${plural(row.record.reverts, "revert")} in ${row.record.window_days} days. Review or override.`,
      risk: null,
      undo: null,
      from: `Autopilot by area · circuit breaker · ${plural(row.record.merges, "merge")} in the window`,
      cost: `Nothing is blocked. A High risk diff in ${row.area} now waits for you at the merge gate; Low and Medium still merge by themselves. Dismiss is remembered on this browser.`,
      since: row.since ? row.since * 1000 : null,
      actions: [
        { key: "review" as const, label: "Review", primary: true },
        { key: "override" as const, label: "Override…" },
        { key: "dismiss" as const, label: "Dismiss" },
      ],
      ref: row.area_key,
    }));
}

/**
 * The inbox's order: risk first, for the items whose source states one; then, within one risk tier, the kinds that block
 * nothing (a demotion) below the kinds that wait on the person (needsyou-demoted); then the oldest first (docs/crew.md), an
 * unknown time last, then the id so a tie never moves. Reversibility and the cost of waiting are ranked by no source today.
 */
export function rank(items: NeedsItem[]): NeedsItem[] {
  return [...items].sort((a, b) => {
    const risk = (a.risk ? RISK_RANK[a.risk] : 3) - (b.risk ? RISK_RANK[b.risk] : 3);
    if (risk) return risk;
    const waiting = Number(BLOCKS_NOTHING.has(a.kind)) - Number(BLOCKS_NOTHING.has(b.kind));
    if (waiting) return waiting;
    if (a.since !== b.since) return (a.since ?? Number.POSITIVE_INFINITY) - (b.since ?? Number.POSITIVE_INFINITY);
    return a.id.localeCompare(b.id);
  });
}

/** The filter chips: one for each kind that has an item, in the designs' order. */
export function viewOf(items: NeedsItem[]): NeedsView {
  const filters = NEEDS_KINDS.filter((kind) => !NO_CHIP.has(kind)).flatMap((kind) => {
    const count = items.filter((item) => item.kind === kind).length;
    return count ? [{ kind, label: KIND_FILTER[kind], count }] : [];
  });
  return { items, filters };
}

export const only = (items: NeedsItem[], kind: NeedsKind | "all") => (kind === "all" ? items : items.filter((item) => item.kind === kind));
