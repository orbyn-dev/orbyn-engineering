import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Thread } from "../../../../../api/types";
import { useComposerChips } from "../../../../../product/state/composerChipStore";
import { useUi } from "../../../../../product/state/ui";
import { useWorkspace } from "../../../../../product/state/workspace";
import {
  DIRECT_DRAFT_STORE_KEY,
  clearDirectStoreForTest,
  directFocusKey,
  getDirectDraft,
  getDirectQuote,
  reloadDirectStoreForTest,
  requestDirectComposerFocus,
  setDirectDraft,
  setDirectQuote,
  useDirectComposerFocus,
  type DirectQuote,
} from "../directStore";
import {
  directPromptWithQuote,
  directQuoteBlock,
  directQuoteKey,
  quoteChipHeader,
  quoteReplyToBot,
  quoteUnavailableMessage,
  settleDirectSend,
} from "../directQuote";

const parent: Thread = {
  id: "lead",
  project_id: "p1",
  title: "Remember notifications",
  engine: "claude",
  model: "sonnet-4-6",
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  created_at: "2026-12-16T09:00:00Z",
  updated_at: "2026-12-16T10:00:00Z",
  active_run: null,
  last_run_state: null,
};

const reply = {
  text: "The keyboard check passes after the dialog fix. The trace is attached.",
  at: "2026-12-16T10:41:00Z",
  authorId: "U2",
  authorName: "U2",
  authorRole: "Builder",
};

const quote: DirectQuote = {
  authorId: "U2",
  authorName: "U2",
  authorRole: "Builder",
  at: "2026-12-16T10:41:00Z",
  text: reply.text,
};

beforeEach(() => {
  clearDirectStoreForTest();
  useComposerChips.setState({ chips: {} });
  useUi.setState({ panelOpen: false, panelTab: null, drafts: {} });
  useWorkspace.setState({ threads: { lead: parent }, missingThreads: {} });
});

afterEach(() => {
  clearDirectStoreForTest();
});

describe("addressed quote into a chosen bot's direct draft", () => {
  it("keys the quote by project, parent thread, recipient and target bot, not the worker/attempt", () => {
    expect(directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U2" }))
      .not.toBe(directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U3" }));
    expect(directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U2" }))
      .not.toBe(directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "chief", botId: "U2" }));
    expect(directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U2" }))
      .not.toBe(directQuoteKey({ projectId: "p1", parentThreadId: "other", recipient: "direct", botId: "U2" }));
  });

  it("quotes a bot reply into that bot's own draft, opens its pane and leaves Chief and other drafts alone", () => {
    const u2Draft = "p1|lead|direct|U2|w2|a2";
    const u3Draft = "p1|lead|direct|U3|w2|a2";
    setDirectDraft(u2Draft, "existing text stays");
    setDirectDraft(u3Draft, "U3 text stays");
    useComposerChips.setState({ chips: { lead: [{ id: "c1", kind: "citation", threadId: "lead", text: "Chief citation stays" }] } });
    useUi.setState({ drafts: { lead: "Chief draft stays" } });

    const result = quoteReplyToBot({
      projectId: "p1",
      parentThreadId: "lead",
      targetBotId: "U2",
      targetBotName: "U2",
      targetRole: "Builder",
      targetAvailable: true,
      reply,
    });

    expect(result.ok).toBe(true);
    if (!result.ok) throw new Error("expected a quote");
    expect(result.key).toBe(directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U2" }));
    expect(result.quote).toEqual({ ...quote, at: "2026-12-16T10:41:00Z" });
    expect(getDirectQuote(result.key)).toEqual(result.quote);
    expect(getDirectDraft(u2Draft)).toBe("existing text stays");
    expect(getDirectDraft(u3Draft)).toBe("U3 text stays");
    expect(getDirectQuote(directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U3" }))).toBeNull();
    expect(useUi.getState().drafts.lead).toBe("Chief draft stays");
    expect(useComposerChips.getState().chips.lead).toEqual([
      { id: "c1", kind: "citation", threadId: "lead", text: "Chief citation stays" },
    ]);
    // Opening/focusing the chosen bot's pane never sends anything.
    expect(useUi.getState().panelTab).toBe("bot:U2");
    expect(useUi.getState().panelOpen).toBe(true);
    expect(directFocusKey("lead", "U2")).toBe("lead|focus|U2");
  });

  it("keeps the quote beside typed text and serializes an attributed blockquote only when asked", () => {
    expect(quoteChipHeader(quote)).toBe("U2 · Builder · " + new Intl.DateTimeFormat("en-GB", { hour: "2-digit", minute: "2-digit", hour12: false }).format(new Date(quote.at)));
    expect(directQuoteBlock(quote)).toBe(`> ${quoteChipHeader(quote)}\n> “${reply.text}”`);
    expect(directPromptWithQuote("Focus the dialog when it opens.", quote))
      .toBe(`${directQuoteBlock(quote)}\n\nFocus the dialog when it opens.`);
    expect(directPromptWithQuote("", quote)).toBe(directQuoteBlock(quote));
    expect(directPromptWithQuote("Only typed text", null)).toBe("Only typed text");
  });

  it("refuses honestly when the target bot is unavailable, when the conversation cannot receive it, or when the reply is empty", () => {
    setDirectDraft("p1|lead|direct|U4|w4|a4", "U4 draft stays");
    const unavailable = quoteReplyToBot({
      projectId: "p1",
      parentThreadId: "lead",
      targetBotId: "U4",
      targetBotName: "U4",
      targetAvailable: false,
      reply,
    });
    expect(unavailable).toEqual({ ok: false, message: quoteUnavailableMessage("U4") });
    expect(unavailable.ok ? "" : unavailable.message).toBe("Couldn’t quote to U4: this bot isn’t available in this conversation. Your draft was not changed.");
    expect(getDirectQuote(directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U4" }))).toBeNull();
    expect(getDirectDraft("p1|lead|direct|U4|w4|a4")).toBe("U4 draft stays");
    expect(useUi.getState().panelTab).toBeNull();

    const archived = quoteReplyToBot({
      projectId: "p1",
      parentThreadId: "lead",
      targetBotId: "U2",
      targetBotName: "U2",
      targetAvailable: true,
      reply,
    });
    expect(archived.ok).toBe(true);
    useWorkspace.setState({ threads: { lead: { ...parent, lifecycle: { pinned_at: null, archived_at: "2026-12-16T11:00:00Z", settled_at: null, snoozed_until: null, unread: false, auto_settle: null, position: 0, parent_thread_id: null, relation: null, permission_mode: "supervised" } } }, missingThreads: {} });
    const gone = quoteReplyToBot({
      projectId: "p1",
      parentThreadId: "lead",
      targetBotId: "U3",
      targetBotName: "U3",
      targetAvailable: true,
      reply,
    });
    expect(gone).toEqual({ ok: false, message: quoteUnavailableMessage("U3") });
    useWorkspace.setState({ threads: { lead: parent }, missingThreads: {} });
    const empty = quoteReplyToBot({
      projectId: "p1",
      parentThreadId: "lead",
      targetBotId: "U2",
      targetBotName: "U2",
      targetAvailable: true,
      reply: { ...reply, text: "   " },
    });
    expect(empty.ok).toBe(false);
    expect(empty.ok ? "" : empty.message).toBe("Couldn’t quote to U2: that reply has no text to quote. Your draft was not changed.");
  });

  it("persists the quote beside the draft across a reload and removes only what is asked", () => {
    const key = directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U2" });
    const draftKey = "p1|lead|direct|U2|w2|a2";
    setDirectDraft(draftKey, "existing text");
    setDirectQuote(key, quote);
    expect(JSON.parse(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY) ?? "null")).toMatchObject({
      v: 1,
      d: { [draftKey]: "existing text" },
      q: { [key]: quote },
    });
    reloadDirectStoreForTest();
    expect(getDirectQuote(key)).toEqual(quote);
    expect(getDirectDraft(draftKey)).toBe("existing text");
    setDirectQuote(key, null);
    expect(getDirectQuote(key)).toBeNull();
    expect(getDirectDraft(draftKey)).toBe("existing text");
  });

  it("drops malformed stored quotes and keeps valid ones without touching drafts", () => {
    const key = directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U2" });
    const draftKey = "p1|lead|direct|U2|w2|a2";
    window.localStorage.setItem(DIRECT_DRAFT_STORE_KEY, JSON.stringify({
      v: 1,
      d: { [draftKey]: "kept draft" },
      q: {
        [key]: quote,
        bad: { authorId: "", authorName: "U2", authorRole: null, at: "now", text: "x" },
        "p1|lead|quote|direct|U3": { authorId: "U3", authorName: "U3", authorRole: null, at: "now", text: "" },
      },
    }));
    reloadDirectStoreForTest();
    expect(getDirectQuote(key)).toEqual(quote);
    expect(getDirectQuote("bad")).toBeNull();
    expect(getDirectQuote("p1|lead|quote|direct|U3")).toBeNull();
    expect(getDirectDraft(draftKey)).toBe("kept draft");
  });

  it("requestDirectComposerFocus notifies only the target bot's subscribers without persisting to storage", () => {
    const u2 = renderHook(() => useDirectComposerFocus("lead", "U2"));
    const u3 = renderHook(() => useDirectComposerFocus("lead", "U3"));
    expect(u2.result.current).toBe(0);
    expect(u3.result.current).toBe(0);

    act(() => requestDirectComposerFocus("lead", "U2"));
    expect(u2.result.current).toBe(1);
    expect(u3.result.current).toBe(0);
    expect(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY)).toBeNull();

    act(() => requestDirectComposerFocus("lead", ""));
    expect(u2.result.current).toBe(1);
    expect(u3.result.current).toBe(0);
    u2.unmount();
    u3.unmount();
  });

  it("settleDirectSend clears an unquoted draft with leading or trailing whitespace while keeping newer edits", () => {
    const draftKey = "p1|lead|direct|U2|w2|a2";
    const quoteKey = directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U2" });
    setDirectDraft(draftKey, "  Run the tests  \n");
    settleDirectSend(draftKey, quoteKey, "Run the tests");
    expect(getDirectDraft(draftKey)).toBe("");

    setDirectDraft(draftKey, "  Run the tests and lint  ");
    settleDirectSend(draftKey, quoteKey, "Run the tests");
    expect(getDirectDraft(draftKey)).toBe("  Run the tests and lint  ");
  });
});
