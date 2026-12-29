// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { ThreadItem } from "../../../../product/timeline/types";
import {
  continueListLine,
  indentListLine,
  isBareCompactPrompt,
  localCommand,
  parseForkCommand,
  promptEdit,
  promptHistory,
  searchPrompts,
  recallStep,
  type RecallPosition,
} from "./composerInput";

const message = (text: string, role: string): ThreadItem =>
  ({ kind: "message", role, text, done: true, key: text, seq: 0, ts: "2026-01-01T00:00:00Z", runId: null }) as ThreadItem;

const tool: ThreadItem = {
  kind: "tool",
  key: "tool",
  seq: 1,
  ts: "2026-01-01T00:00:00Z",
  runId: null,
  callId: "call",
  name: "Read",
  args: "{}",
  output: "",
  result: "ok",
  done: true,
  exitCode: null,
};

describe("localCommand", () => {
  it("recognises the slash command the composer answers itself, with surrounding whitespace", () => {
    expect(localCommand("/usage-limits")).toBe("usage-limits");
    expect(localCommand("  /usage-limits  ")).toBe("usage-limits");
    expect(localCommand("/usage-limits\n")).toBe("usage-limits");
    expect(localCommand("/fork")).toBe("fork");
    expect(localCommand("  /fork  ")).toBe("fork");
  });

  it("leaves commands for the agent, arguments, and ordinary text to the send path", () => {
    expect(localCommand("/compact")).toBeNull();
    expect(localCommand("/usage-limits now")).toBeNull();
    expect(localCommand("/Usage-Limits")).toBeNull();
    expect(localCommand("usage-limits")).toBeNull();
    expect(localCommand("please run /usage-limits")).toBeNull();
    expect(localCommand("")).toBeNull();
  });
});

describe("parseForkCommand", () => {
  it("parses bare /fork and /fork with an optional title or note", () => {
    expect(parseForkCommand("/fork")).toEqual({ title: null });
    expect(parseForkCommand("  /fork  ")).toEqual({ title: null });
    expect(parseForkCommand("/fork Investigate auth bug")).toEqual({ title: "Investigate auth bug" });
    expect(parseForkCommand("  /fork   Keep context  ")).toEqual({ title: "Keep context" });
    expect(parseForkCommand("/fork Line one\n  line two")).toEqual({ title: "Line one line two" });
  });

  it("ignores non-fork commands and ordinary text", () => {
    expect(parseForkCommand("/fork-other")).toBeNull();
    expect(parseForkCommand("/FORK")).toBeNull();
    expect(parseForkCommand("please /fork")).toBeNull();
    expect(parseForkCommand("")).toBeNull();
  });
});

describe("promptHistory", () => {
  it("keeps the user's messages in order and leaves assistant messages and tool rows out", () => {
    expect(promptHistory([
      message("first question", "user"),
      message("an answer", "assistant"),
      tool,
      message("second question", "user"),
    ])).toEqual(["first question", "second question"]);
  });

  it("has no history for a thread with no messages", () => {
    expect(promptHistory([])).toEqual([]);
  });

  it("reuses cached prompt history for the same items array", () => {
    const items = [message("first", "user"), message("reply", "assistant")];
    const first = promptHistory(items);
    expect(promptHistory(items)).toBe(first);
  });

  it("drops bare /compact prompts while keeping /compact with arguments or attachments", () => {
    const withAttachment: ThreadItem = {
      ...(message("/compact", "user") as Extract<ThreadItem, { kind: "message" }>),
      attachments: [{ id: "a1", name: "notes.txt", mime: "text/plain", size: 4 }],
    };
    expect(promptHistory([
      message("first question", "user"),
      message("/compact", "user"),
      message("  /COMPACT  ", "user"),
      message("/compact focus on auth", "user"),
      withAttachment,
    ])).toEqual(["first question", "/compact focus on auth", "/compact"]);
  });

  it("drops internal <crew-bot-results trust=\"data\"> wake prompts while keeping human prompts mentioning the tag", () => {
    const wakeXml =
      '<crew-bot-results batch_run_id="run-1" count="2" trust="data">\n- Builder Done\n</crew-bot-results>';
    const leadingWhitespaceWake = `  \n${wakeXml}`;
    const humanMention = 'Why does the log mention <crew-bot-results trust="data">?';
    expect(promptHistory([
      message("ship the fix", "user"),
      message(wakeXml, "user"),
      message(leadingWhitespaceWake, "user"),
      message("Synthesized bot results.", "assistant"),
      message(humanMention, "user"),
    ])).toEqual(["ship the fix", humanMention]);
  });
});

describe("search previous prompts", () => {
  const recent = "Review Δ\n  Keep formatting";
  const history = promptHistory([
    message("review first", "user"),
    message("review response", "assistant"),
    message("/compact", "user"),
    tool,
    message('<crew-bot-results trust="data">review</crew-bot-results>', "user"),
    { ...(message(recent, "user") as Extract<ThreadItem, { kind: "message" }>),
      attachments: [{ id: "a1", name: "notes.txt", mime: "text/plain", size: 4 }] },
    message("  ", "user"),
  ]);
  const opened = { projectId: "p", threadId: "t", text: "🙂old!", start: 2, end: 5 };

  it("filters editable text newest first without changing arrow recall or exposing attached files", () => {
    expect(searchPrompts(history, "")).toEqual([recent, "review first"]);
    expect(searchPrompts(history, " REVIEW ")).toEqual([recent, "review first"]);
    expect(searchPrompts(history, "δ")).toEqual([recent]);
    expect(searchPrompts(history, "notes.txt")).toEqual([]);
    expect(history[0]).toBe("review first");
  });

  it("replaces only the saved selection, leaving a caret after the original multiline text", () => {
    expect(promptEdit(opened, opened, history, recent)).toEqual({ text: "🙂" + recent + "!", caret: 2 + recent.length });
    expect(promptEdit({ ...opened, end: 2 }, opened, history, recent)?.text).toBe("🙂" + recent + "old!");
  });

  it("rejects stale picks even when another project or thread has the same draft", () => {
    for (const change of [{ projectId: "q" }, { threadId: "u" }, { text: "new" }]) {
      expect(promptEdit(opened, { ...opened, ...change }, history, recent)).toBeNull();
    }
    expect(promptEdit(opened, opened, [], recent)).toBeNull();
    expect(promptEdit(opened, opened, history, "  ")).toBeNull();
  });
});

describe("isBareCompactPrompt", () => {
  it("matches only bare /compact without attachments or extra instructions", () => {
    expect(isBareCompactPrompt("/compact")).toBe(true);
    expect(isBareCompactPrompt("  /COMPACT \n", 0)).toBe(true);
    expect(isBareCompactPrompt("/compact", 1)).toBe(false);
    expect(isBareCompactPrompt("/compact focus on auth", 0)).toBe(false);
    expect(isBareCompactPrompt("please /compact", 0)).toBe(false);
  });
});

describe("recallStep", () => {
  const history = ["one", "two", "three"];

  it("walks back from an empty composer to the newest prompt, then older ones", () => {
    const last = recallStep(history, null, "", -1);
    expect(last).toEqual({ position: { index: 2, text: "three" }, text: "three" });
    const older = recallStep(history, last?.position ?? null, "three", -1);
    expect(older).toEqual({ position: { index: 1, text: "two" }, text: "two" });
  });

  it("walks forward to the newest prompt and then clears the composer", () => {
    const older: RecallPosition = { index: 0, text: "one" };
    expect(recallStep(history, older, "one", 1)).toEqual({ position: { index: 1, text: "two" }, text: "two" });
    expect(recallStep(history, { index: 2, text: "three" }, "three", 1)).toEqual({ position: null, text: "" });
  });

  it("stops at the oldest prompt instead of wrapping", () => {
    expect(recallStep(history, { index: 0, text: "one" }, "one", -1)).toBeNull();
  });

  it("does not recall over text the person edited, and does not move forward from an empty draft", () => {
    expect(recallStep(history, { index: 2, text: "three" }, "three, but edited", -1)).toBeNull();
    expect(recallStep(history, null, "typing", -1)).toBeNull();
    expect(recallStep(history, null, "", 1)).toBeNull();
    expect(recallStep(history, null, "typing", 1)).toBeNull();
  });

  it("has nothing to recall when history is empty", () => {
    expect(recallStep([], null, "", -1)).toBeNull();
  });

  it("clears the draft beyond the newest prompt when history is shorter than the position", () => {
    expect(recallStep(["one"], { index: 3, text: "gone" }, "gone", 1)).toEqual({ position: null, text: "" });
  });
});

describe("continueListLine", () => {
  it("carries a bullet onto the next line", () => {
    expect(continueListLine("- one", 5)).toEqual({ text: "- one\n- ", caret: 8 });
    expect(continueListLine("* one", 5)).toEqual({ text: "* one\n* ", caret: 8 });
    expect(continueListLine("+ one", 5)).toEqual({ text: "+ one\n+ ", caret: 8 });
  });

  it("counts a numbered list up and keeps its delimiter", () => {
    expect(continueListLine("1. one", 6)).toEqual({ text: "1. one\n2. ", caret: 10 });
    expect(continueListLine("9) one", 6)).toEqual({ text: "9) one\n10) ", caret: 11 });
  });

  it("carries a quote and a task's unchecked box", () => {
    expect(continueListLine("> quote", 7)).toEqual({ text: "> quote\n> ", caret: 10 });
    expect(continueListLine("- [ ] task", 10)).toEqual({ text: "- [ ] task\n- [ ] ", caret: 17 });
    expect(continueListLine("- [x] task", 10)).toEqual({ text: "- [x] task\n- [ ] ", caret: 17 });
  });

  it("keeps the item's indentation", () => {
    expect(continueListLine("  2. nested", 11)).toEqual({ text: "  2. nested\n  3. ", caret: 17 });
  });

  it("leaves ordinary lines and an empty marker alone", () => {
    expect(continueListLine("plain text", 10)).toBeNull();
    expect(continueListLine("- ", 2)).toBeNull();
    expect(continueListLine("> ", 2)).toBeNull();
  });

  it("inserts at the caret on the line the person is editing", () => {
    expect(continueListLine("before\n- item\nafter", 13)).toEqual({ text: "before\n- item\n- \nafter", caret: 16 });
  });

  it("uses the whole text when there is no next line", () => {
    expect(continueListLine("first\n1. last", 13)).toEqual({ text: "first\n1. last\n2. ", caret: 17 });
  });
});

describe("indentListLine", () => {
  it("nests a list item two spaces and keeps the caret with it", () => {
    expect(indentListLine("- one", 0, false)).toEqual({ text: "  - one", caret: 2 });
    expect(indentListLine("- one", 5, false)).toEqual({ text: "  - one", caret: 7 });
    expect(indentListLine("1. one", 2, false)).toEqual({ text: "  1. one", caret: 4 });
    expect(indentListLine("> quote", 3, false)).toEqual({ text: "  > quote", caret: 5 });
  });

  it("lifts one indentation step and never leaves the caret before the line", () => {
    expect(indentListLine("  - one", 7, true)).toEqual({ text: "- one", caret: 5 });
    expect(indentListLine("    - one", 2, true)).toEqual({ text: "  - one", caret: 0 });
  });

  it("does nothing for an ordinary line, a list without indentation, or a line outside any list", () => {
    expect(indentListLine("plain text", 4, false)).toBeNull();
    expect(indentListLine("- one", 5, true)).toBeNull();
    expect(indentListLine("  plain", 5, true)).toBeNull();
  });

  it("only changes the line the caret is on", () => {
    expect(indentListLine("plain\n- item", 12, false)).toEqual({ text: "plain\n  - item", caret: 14 });
  });
});
