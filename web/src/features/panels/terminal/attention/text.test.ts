// @vitest-environment node
import { describe, expect, it } from "vitest";
import { engineName, formatWaitDuration, itemTitle, notificationText, toastText, whyLine } from "./text";

const entry = (over: Record<string, unknown> = {}) => ({ id: "a", threadId: "t1", terminalId: "tm", terminalTitle: "dev", engine: "claude", kind: "yes_no" as const, since: 0, toldAt: 0, excerpt: ["Overwrite? (y/N)"], seq: 1, dismissed: false, cleared: null, ...over });

describe("copy", () => {
  it("names the engine families and never an inherited key", () => {
    expect(engineName("claude")).toBe("Claude Code");
    expect(engineName("codex")).toBe("Codex");
    expect(engineName("toString")).toBe("toString");
    expect(engineName("x".repeat(80)).length).toBe(40);
  });
  it("titles an item as the frames do", () => {
    expect(itemTitle(entry())).toBe("Claude Code in the terminal “dev” is waiting for an answer.");
    expect(itemTitle(entry({ kind: "secret" }))).toBe("Claude Code asked for a password in the terminal “dev”.");
  });
  it("a notification for a question carries the question, and for a secret never the prompt", () => {
    expect(notificationText(entry(), "Fix login")).toContain("Overwrite? (y/N)");
    const secret = notificationText(entry({ kind: "secret", excerpt: ["Password:"] }), "Fix login");
    expect(secret).toBe("Claude Code is waiting for a password");
    expect(secret).not.toContain("Password:");
    const toast = toastText(entry({ kind: "secret", excerpt: ["Password:"] }), "Fix login");
    expect(toast).toBe("Claude Code is waiting for a password");
    expect(toast).not.toContain("Password:");
    expect(toastText(entry(), "Fix login")).toBe("Claude Code needs you in “dev” · Fix login");
  });
  it("a secret's toast and notification carry no excerpt, label, terminal title or thread title", () => {
    const hostile = entry({ kind: "secret", excerpt: ["[sudo] password for dev:"], terminalTitle: "ssh root@prod: enter token" });
    for (const text of [toastText(hostile, "Fix login"), notificationText(hostile, "Fix login")]) {
      expect(text).toBe("Claude Code is waiting for a password");
      expect(text).not.toMatch(/sudo|dev:|ssh|prod|token|Fix login/);
    }
  });
  it("says why, in seconds under 60s and minutes/hours/days for longer waits, while keeping secrets private", () => {
    expect(whyLine(entry({ since: 1000 }), 39_000)).toBe("It stopped printing 38 s ago, and its last line reads like a question.");
    expect(whyLine(entry({ since: 0 }), 60_000)).toBe("It stopped printing 1m ago, and its last line reads like a question.");
    expect(whyLine(entry({ since: 0 }), 120_000)).toBe("It stopped printing 2m ago, and its last line reads like a question.");
    expect(whyLine(entry({ since: 0 }), 3_900_000)).toBe("It stopped printing 1h 5m ago, and its last line reads like a question.");
    expect(whyLine(entry({ since: 0 }), 1_500_000_000)).toBe("It stopped printing 17d 8h ago, and its last line reads like a question.");
    expect(formatWaitDuration(-5)).toBe("0 s");
    expect(formatWaitDuration(59)).toBe("59 s");
    expect(formatWaitDuration(3600)).toBe("1h");
    expect(formatWaitDuration(86_400)).toBe("1d");
    const secretWhy = whyLine(entry({ kind: "secret", since: 0 }), 1_500_000_000);
    expect(secretWhy).toContain("Type it in the terminal");
    expect(secretWhy).not.toMatch(/17d|ago/);
  });
});
