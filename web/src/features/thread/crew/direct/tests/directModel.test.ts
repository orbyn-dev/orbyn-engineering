import { describe, expect, it } from "vitest";
import { botDirectModel, directDraftKey, directStatusCopy, newClientMessageId } from "../directModel";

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

  it("creates distinct durable client ids", () => {
    const first = newClientMessageId();
    const second = newClientMessageId();
    expect(first).toMatch(/^cmsg-/);
    expect(first).not.toBe(second);
  });
});
