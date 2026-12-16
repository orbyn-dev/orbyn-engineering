import { describe, expect, it } from "vitest";
import type { SessionQuestion } from "../../../../../generated/SessionQuestion";
import {
  questionCountSummary,
  questionOutlineOf,
  questionsForWorker,
} from "../questionOutline";

const at = (hour: number, minute: number, second = 0) => new Date(2026, 11, 16, hour, minute, second).toISOString();

const prompt = (over: Record<string, unknown> = {}) => ({
  header: "Command approval",
  question: "Run cargo test -p orbyn-core approval in the worktree?",
  options: ["Allow once", "Always allow this command", "Deny"],
  multi_select: false,
  allow_other: false,
  secret: false,
  ...over,
});

const question = (over: Partial<SessionQuestion> = {}): SessionQuestion => ({
  id: "q-1",
  thread_id: "w-build",
  worker_thread_id: "w-build",
  task_id: "T-controls",
  state: "pending",
  asked_at: at(10, 10),
  decided_at: null,
  answer_option_labels: [],
  prompts: [prompt()],
  ...over,
});

describe("question outline model", () => {
  it("maps a pending question with prompts, advertised options and its worker/task links", () => {
    const outline = questionOutlineOf([question()]);
    expect(outline).toMatchObject({ known: true, pending: 1, answered: 0, closed: 0 });
    const row = outline.rows[0]!;
    expect(row).toMatchObject({
      id: "q-1", state: "pending", stateLabel: "Pending", tone: "wait",
      askedClock: "10:10", decidedClock: null, workerThreadId: "w-build", taskId: "T-controls", ownThread: false,
      answerText: "Awaiting answer.", answerNote: null, answerLabels: [], hasSecret: false,
    });
    expect(row.prompts).toEqual([{
      key: "prompt:0", header: "Command approval", question: "Run cargo test -p orbyn-core approval in the worktree?",
      options: ["Allow once", "Always allow this command", "Deny"], multiSelect: false, allowOther: false, secret: false,
    }]);
  });

  it("shows only recorded advertised labels for non-secret prompts and never claims a free-text answer", () => {
    const answered = questionOutlineOf([question({
      state: "answered", decided_at: at(10, 20), answer_option_labels: ["Allow once"],
      prompts: [prompt({ multi_select: true, allow_other: true }), prompt({ header: "Scope", question: "Which checks?", options: ["Focus", "Narrow"], multi_select: true, allow_other: false })],
    })]).rows[0]!;
    expect(answered).toMatchObject({ state: "answered", stateLabel: "Answered", tone: "good", decidedClock: "10:20" });
    expect(answered.answerText).toBe("Recorded choice: Allow once.");
    expect(answered.answerNote).toBe("Only advertised option labels are recorded; typed free text is never shown.");
    expect(answered.prompts[0]).toMatchObject({ multiSelect: true, allowOther: true });

    const noLabel = questionOutlineOf([question({ state: "answered", decided_at: at(10, 20), answer_option_labels: [] })]).rows[0]!;
    expect(noLabel.answerText).toBe("Answered · no advertised option label recorded; typed free text is never shown.");
    expect(noLabel.answerNote).toBeNull();
  });

  it("never surfaces a secret answer: secret prompts carry no answer and mixed rows label only non-secret choices", () => {
    const secretOnly = questionOutlineOf([question({
      state: "answered", decided_at: at(10, 20),
      prompts: [prompt({ header: "Sign-in", question: "Enter the staging passcode", options: [], secret: true })],
    })]).rows[0]!;
    expect(secretOnly.hasSecret).toBe(true);
    expect(secretOnly.answerLabels).toEqual([]);
    expect(secretOnly.answerText).toBe("Answered · secret prompt; the answer value is masked and never shown.");
    expect(secretOnly.answerText.toLowerCase()).not.toContain("passcode");
    expect(secretOnly.prompts[0]).toMatchObject({ secret: true, options: [] });

    const mixed = questionOutlineOf([question({
      state: "answered", decided_at: at(10, 20), answer_option_labels: ["Allow once"],
      prompts: [prompt(), prompt({ header: "Sign-in", question: "Enter the passcode", options: ["Use device code"], multi_select: false, allow_other: false, secret: true })],
    })]).rows[0]!;
    expect(mixed.answerText).toBe("Recorded choice (non-secret prompts only): Allow once.");
    expect(mixed.answerNote).toBe("Only advertised option labels are recorded; typed free text and secret answers are never shown.");

    const mixedNoLabel = questionOutlineOf([question({
      state: "answered", decided_at: at(10, 20), answer_option_labels: [],
      prompts: [prompt(), prompt({ header: "Sign-in", question: "Enter the passcode", options: [], secret: true })],
    })]).rows[0]!;
    expect(mixedNoLabel.answerText).toBe("Answered · secret answer not shown; no advertised option label was recorded for the other prompts.");

    // Pending secret prompts warn that the answer will never be shown.
    const pendingSecret = questionOutlineOf([question({ prompts: [prompt({ options: [], secret: true })] })]).rows[0]!;
    expect(pendingSecret.answerNote).toBe("Any secret prompt's answer will never be shown.");
    expect(pendingSecret.answerText).toBe("Awaiting answer.");
  });

  it("marks dismissed, expired and unreported states honestly, without inventing a decided time or answer", () => {
    const rows = questionOutlineOf([
      question({ id: "q-d", state: "dismissed", decided_at: at(10, 30), answer_option_labels: [] }),
      question({ id: "q-e", state: "expired", decided_at: null, answer_option_labels: [] }),
      question({ id: "q-x", state: "something-new", decided_at: null, answer_option_labels: [] }),
      question({ id: "q-a", state: "answered", decided_at: null, answer_option_labels: [] }),
    ]);
    expect(rows.rows.map((row) => [row.state, row.stateLabel, row.tone])).toEqual([
      ["dismissed", "Dismissed", "muted"],
      ["expired", "Expired", "muted"],
      ["unknown", "State not reported", "muted"],
      ["answered", "Answered", "good"],
    ]);
    expect(rows.rows[0]!.answerText).toBe("Dismissed without a recorded answer.");
    expect(rows.rows[1]!.answerText).toBe("Expired without a recorded answer.");
    expect(rows.rows[1]!.decidedClock).toBeNull();
    expect(rows.rows[2]!.answerText).toBe("State not reported; no claim is made about an answer.");
    expect(rows.rows[3]!.decidedClock).toBeNull();
    expect(rows).toMatchObject({ known: true, pending: 0, answered: 1, closed: 2 });
  });

  it("keeps the reported order, own-thread rows, deduped labels and drops malformed rows instead of guessing", () => {
    const outline = questionOutlineOf([
      question({ id: "q-2", asked_at: at(10, 20), worker_thread_id: null, thread_id: "lead", task_id: null }),
      question({ id: "q-1", asked_at: at(10, 10) }),
      question({ id: "bad\u0000id" }),
      question({ id: "q-empty", prompts: [] }),
      question({
        id: "q-3",
        prompts: [prompt({
          header: "\u0000", question: "\u0000", options: ["\u0000", "Keep", "Keep"], multi_select: false, allow_other: false, secret: false,
        })],
        answer_option_labels: ["Allow once", "Allow once", "\u0000"],
      }),
    ]);
    expect(outline.rows.map((row) => row.id)).toEqual(["q-2", "q-1", "q-3"]);
    expect(outline.rows[0]).toMatchObject({ ownThread: true, workerThreadId: null, taskId: null });
    expect(outline.rows[0]!.askedClock).toBe("10:20");
    const sanitized = outline.rows[2]!;
    expect(sanitized.prompts[0]).toMatchObject({ header: "", question: "Question text unavailable.", options: ["Keep", "Keep"] });
    expect(sanitized.answerLabels).toEqual(["Allow once"]);
  });

  it("summarises counts and distinguishes unknown from none", () => {
    const known = questionOutlineOf([
      question({ id: "a", state: "pending" }),
      question({ id: "b", state: "answered", decided_at: at(10, 30) }),
      question({ id: "c", state: "dismissed", decided_at: at(10, 31) }),
      question({ id: "d", state: "expired", decided_at: at(10, 32) }),
    ]);
    expect(questionCountSummary(known)).toBe("4 · 1 pending · 1 answered · 2 closed");
    expect(questionCountSummary(questionOutlineOf([]))).toBe("0");
    expect(questionOutlineOf(null)).toMatchObject({ known: false, rows: [] });
    expect(questionOutlineOf(undefined)).toMatchObject({ known: false, rows: [] });
    expect(questionCountSummary(questionOutlineOf(undefined))).toBe("");
  });

  it("attributes questions to a worker only through its own worker thread or task link", () => {
    const rows = [
      question({ id: "w-build", thread_id: "w-build", worker_thread_id: "w-build", task_id: "T-controls" }),
      question({ id: "w-thread", thread_id: "w-build", worker_thread_id: null, task_id: null }),
      question({ id: "w-review", thread_id: "w-review", worker_thread_id: "w-review", task_id: "T-keyboard" }),
      question({ id: "lead", thread_id: "lead", worker_thread_id: null, task_id: null }),
    ];
    expect(questionsForWorker(rows, "w-build")?.map((row) => row.id)).toEqual(["w-build", "w-thread"]);
    expect(questionsForWorker(rows, "w-review")?.map((row) => row.id)).toEqual(["w-review"]);
    expect(questionsForWorker(rows, null)).toEqual([]);
    expect(questionsForWorker(rows, "  ")).toEqual([]);
    expect(questionsForWorker(rows, "w-unknown")).toEqual([]);
    expect(questionsForWorker(undefined, "w-build")).toBeNull();
    expect(questionsForWorker(null, "w-build")).toBeNull();
    expect(questionsForWorker([], "w-build")).toEqual([]);
  });
});
