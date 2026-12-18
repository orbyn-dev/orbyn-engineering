import { describe, expect, it } from "vitest";
import type { DirectBotMessage } from "../../../../../generated/DirectBotMessage";
import {
  botDirectModel,
  directDraftKey,
  directFailureKind,
  directReasonCodeOf,
  directStatusCopy,
  DISPATCH_FAILED_REASON_PREFIX,
  isEditableQueuedMessage,
  mergeConfirmedMessage,
  newClientMessageId,
  REMOVED_BEFORE_START_REASON,
} from "../directModel";

describe("direct bot model", () => {
  it("offers steer with explicit queue and Stop while a bot is running", () => {
    const model = botDirectModel("U2", "executing", false);
    expect(model).toMatchObject({
      mode: "running",
      primary: "steer",
      primaryLabel: "Steer U2",
      secondary: "queue",
      secondaryLabel: "Queue for U2",
      canStop: true,
      readOnly: false,
    });
    expect(model.enterHint).toBe("Enter: Steer U2 · Queue explicit · Stop separate");
  });

  it("queues while a bot is queued and continues while paused or dormant with a session", () => {
    expect(botDirectModel("U2", "queued", false)).toMatchObject({ primary: "queue", primaryLabel: "Queue for U2", canStop: false });
    const paused = botDirectModel("U2", "paused", true);
    expect(paused).toMatchObject({ mode: "paused", primary: "continue", primaryLabel: "Continue U2", secondary: null });
    expect(paused.statusLine).toContain("cannot answer the pending approval");
    const stopped = botDirectModel("U2", "dormant", true);
    expect(stopped).toMatchObject({ mode: "dormant", primary: "continue", secondary: "send", secondaryLabel: "Send as new message" });
    expect(stopped.statusLine).toContain("replacement attempt is never used automatically");
    const fresh = botDirectModel("U2", "dormant", false);
    expect(fresh).toMatchObject({ primary: "send", primaryLabel: "Send to U2", secondary: null });
    expect(fresh.ariaLabel).toBe("Message U2");
  });

  it("keeps a retired session read-only with no direct action", () => {
    const retired = botDirectModel("U2", "retired", true);
    expect(retired).toMatchObject({ mode: "retired", readOnly: true, primary: null, canStop: false });
    expect(retired.statusLine).toContain("read-only");
    expect(retired.statusLine).toContain("viewing starts no run");
  });

  it("keys drafts by project, parent thread, recipient, bot, worker session and attempt", () => {
    const base = { projectId: "p1", parentThreadId: "lead", recipient: "direct" as const, botId: "U2", workerThreadId: "w2", attemptId: "a2" };
    const key = directDraftKey(base);
    expect(key).toBe("p1|lead|direct|U2|w2|a2");
    expect(directDraftKey({ ...base, recipient: "chief" })).not.toBe(key);
    expect(directDraftKey({ ...base, workerThreadId: "w3" })).not.toBe(key);
    expect(directDraftKey({ ...base, attemptId: "a3" })).not.toBe(key);
    expect(directDraftKey({ ...base, parentThreadId: "other" })).not.toBe(key);
    expect(directDraftKey({ ...base, projectId: "p2" })).not.toBe(key);
    expect(directDraftKey({ ...base, workerThreadId: null, attemptId: null })).toBe("p1|lead|direct|U2|no-session|no-attempt");
  });

  it("labels acknowledgments truthfully without claiming delivery early", () => {
    expect(directStatusCopy("queued", "send", "U2")).toMatchObject({ label: "Queued", detail: "Queued for U2 · waiting for the bot slot." });
    expect(directStatusCopy("accepted", "send", "U2")).toMatchObject({ label: "Accepted" });
    expect(directStatusCopy("delivered", "steer", "U2")).toMatchObject({ label: "Delivered", detail: "Delivered to U2's running turn." });
    expect(directStatusCopy("declined", "send", "U2", "This bot is paused.")).toMatchObject({ label: "Declined", detail: "Declined · This bot is paused." });
    expect(directStatusCopy("uncertain", "send", "U2")).toMatchObject({ label: "Uncertain" });
    expect(directStatusCopy("uncertain", "send", "U2").detail).toContain("may have received it");
    expect(directStatusCopy("declined", "send", "U2").detail).toBe("Declined by U2 before dispatch.");
  });

  it("shows a dispatch failure before any run as Not started, without changing declined/removed/uncertain", () => {
    const reason = DISPATCH_FAILED_REASON_PREFIX + "The bot session could not be reached.";
    expect(directStatusCopy("declined", "send", "U2", reason)).toEqual({
      label: "Not started",
      tone: "bad",
      detail: "Not started · " + reason,
    });
    expect(directFailureKind("declined", reason)).toBe("not-started");
    expect(directFailureKind("declined", "Removed before it started.")).toBeNull();
    expect(directFailureKind("declined", "This bot is paused.")).toBeNull();
    expect(directFailureKind("uncertain", reason)).toBeNull();
    expect(directStatusCopy("declined", "queue", "U2", "Removed before it started.")).toMatchObject({
      label: "Declined",
      detail: "Declined · Removed before it started.",
    });
    expect(directStatusCopy("uncertain", "send", "U2", "The bot session did not confirm the run.")).toMatchObject({
      label: "Uncertain",
      detail: "Delivery uncertain · The bot session did not confirm the run.",
    });
  });

  it("prefers W10's reason_code over the reason text and keeps the prefix fallback for old rows", () => {
    expect(directReasonCodeOf({ reason_code: "not_dispatched" })).toBe("not_dispatched");
    expect(directReasonCodeOf({ reason_code: null })).toBeNull();
    expect(directReasonCodeOf({})).toBeNull();
    // Code wins even when the reason text is not the prefix (a real row carries both).
    expect(directFailureKind("declined", "free-form reason", "not_dispatched")).toBe("not-started");
    expect(directFailureKind("declined", "The message was not dispatched: x", "removed_before_start")).toBeNull();
    expect(directFailureKind("uncertain", "The bot session did not confirm the run.", "run_unconfirmed")).toBeNull();
    expect(directStatusCopy("declined", "send", "U2", "free-form reason", "not_dispatched")).toMatchObject({ label: "Not started", detail: "Not started · free-form reason" });
    // Old rows without a code fall back to the literal prefix only.
    expect(directFailureKind("declined", "The message was not dispatched: x")).toBe("not-started");
    expect(directFailureKind("declined", "The message was not dispatched: x", null)).toBe("not-started");
    expect(directFailureKind("declined", "Could not resolve the saved model.", null)).toBeNull();
    expect(directFailureKind("declined", "Removed before it started.", "removed_before_start")).toBeNull();
  });

  it("creates distinct durable client ids", () => {
    const first = newClientMessageId();
    const second = newClientMessageId();
    expect(first).toMatch(/^cmsg-/);
    expect(first).not.toBe(second);
  });
});

describe("queued message helpers", () => {
  const message = (over: Partial<DirectBotMessage> = {}): DirectBotMessage => ({
    id: "m-q1", thread_id: "lead", project_id: "p1", bot_id: "U2", client_message_id: "cmsg-q1",
    action: "queue", status: "queued", attachments: [], queued_text: "Original prompt", task_id: "task-q1",
    worker_thread_id: null, reason: null, created_at: "2026-12-16T10:00:00Z", updated_at: "2026-12-16T10:00:00Z", ...over,
  });

  it("marks only a queued row with a readable waiting prompt as editable", () => {
    expect(isEditableQueuedMessage(message())).toBe(true);
    expect(isEditableQueuedMessage(message({ queued_text: null }))).toBe(false);
    expect(isEditableQueuedMessage(message({ queued_text: "   " }))).toBe(false);
    expect(isEditableQueuedMessage(message({ status: "accepted" }))).toBe(false);
    expect(isEditableQueuedMessage(message({ status: "delivered", queued_text: "old" }))).toBe(false);
    expect(isEditableQueuedMessage(message({ status: "declined", reason: REMOVED_BEFORE_START_REASON, queued_text: null }))).toBe(false);
  });

  it("merges a server-confirmed copy over the polled row by timestamp, letting a newer polled state win", () => {
    const polled = message({ updated_at: "2026-12-16T10:00:00Z" });
    const confirmed = message({ queued_text: "Edited prompt", updated_at: "2026-12-16T10:01:00Z" });
    expect(mergeConfirmedMessage(polled, confirmed).queued_text).toBe("Edited prompt");
    // A later polled accepted state supersedes an older queued confirmation.
    expect(mergeConfirmedMessage(message({ status: "accepted", queued_text: null, updated_at: "2026-12-16T10:02:00Z" }), confirmed).status).toBe("accepted");
    // Equal timestamps: confirmed wins except when the polled state already moved beyond queued.
    expect(mergeConfirmedMessage(polled, message({ queued_text: "Same tick edit" })).queued_text).toBe("Same tick edit");
    expect(mergeConfirmedMessage(message({ status: "delivered", updated_at: confirmed.updated_at }), confirmed).status).toBe("delivered");
    // The wire omits queued_text once the item is picked up; the merge must not keep the old prompt.
    expect(
      mergeConfirmedMessage(
        message({ queued_text: "Old prompt", updated_at: "2026-12-16T10:00:00Z" }),
        message({ status: "queued", queued_text: null, updated_at: "2026-12-16T10:01:00Z" }),
      ).queued_text,
    ).toBeNull();
    expect(
      mergeConfirmedMessage(
        message({ queued_text: "Old prompt", updated_at: "2026-12-16T10:00:00Z" }),
        message({ status: "declined", reason: REMOVED_BEFORE_START_REASON, queued_text: null, updated_at: "2026-12-16T10:01:00Z" }),
      ).queued_text,
    ).toBeNull();
  });
});