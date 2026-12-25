import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../../../api/client";
import * as sse from "../../../../../api/sse";
import type { Thread, WireThreadEvent } from "../../../../../api/types";
import type { DelegatedBotSummary } from "../../../../../generated/DelegatedBotSummary";
import { useComposerChips } from "../../../../../product/state/composerChipStore";
import { useConnection } from "../../../../../product/state/connection";
import { useUi } from "../../../../../product/state/ui";
import { useWorkspace } from "../../../../../product/state/workspace";
import { BotSessionPanel } from "../../BotSessionPanel";
import { clearBotTranscriptCacheForTest } from "../../useBotSessionTranscript";
import { directDraftKey } from "../directModel";
import { directQuoteKey, quoteChipHeader } from "../directQuote";
import { clearDirectStoreForTest, getDirectDraft, getDirectQuote, setDirectDraft } from "../directStore";

const replyAt = new Date(2026, 11, 16, 10, 41).toISOString();
const replyText = "The keyboard check passes after the dialog fix. The trace is attached.";

function makeBot(state: DelegatedBotSummary["state"]): DelegatedBotSummary {
  return {
    thread_id: "thread-main",
    bot_id: "U2",
    bot_name: "U2",
    role: "builder",
    face_shape: "hex",
    face_color: "blue",
    state,
    status_label: state === "retired" ? "Retired" : "Working",
    active_task_id: "task-build-1",
    queue_depth: 0,
    worker_thread_id: "worker-t-1",
  };
}

const sessionView = {
  thread_id: "thread-main",
  project_id: "proj-1",
  generated_at: new Date(2026, 11, 16, 10, 45).toISOString(),
  environment: { project_name: "Atlas", trusted: true, branch: "main" },
  workers: [{
    bot_id: "U2", bot_name: "U2", role: "builder", group: "running", status_label: "Working",
    queue_depth: 0, context_percent: 51, cumulative_tokens: 5_800_000,
    source: "goal", worker_thread_id: "worker-t-1", task_id: "T1",
  }],
  shared_tasks: [],
  background_jobs: [],
  notices: [],
};

function wire(seq: number, event: WireThreadEvent["event"]): WireThreadEvent {
  return { seq, thread_id: "worker-t-1", run_id: "run-1", ts: replyAt, event };
}

const workerThread = {
  id: "worker-t-1", project_id: "proj-1", title: "U2 worker", engine: "claude", model: "sonnet-4-6",
  cwd: "/repo", worktree: null, skill_profile: null, scratch: false,
  created_at: new Date(2026, 11, 16, 10, 0).toISOString(), updated_at: new Date(2026, 11, 16, 10, 41).toISOString(),
  active_run: null, last_run_state: "completed",
} as Thread;

const parentThread = {
  id: "thread-main", project_id: "proj-1", title: "Remember notifications", engine: "claude", model: "sonnet-4-6",
  cwd: "/repo", worktree: null, skill_profile: null, scratch: false,
  created_at: new Date(2026, 11, 16, 9, 0).toISOString(), updated_at: new Date(2026, 11, 16, 10, 41).toISOString(),
  active_run: null, last_run_state: null,
} as Thread;

const draftKey = directDraftKey({
  projectId: "proj-1", parentThreadId: "thread-main", recipient: "direct", botId: "U2",
  workerThreadId: "worker-t-1", attemptId: "task-build-1",
});
const quoteKey = directQuoteKey({ projectId: "proj-1", parentThreadId: "thread-main", recipient: "direct", botId: "U2" });

let posts: unknown[];
let handlers: sse.StreamHandlers | null;

beforeEach(() => {
  posts = [];
  handlers = null;
  clearBotTranscriptCacheForTest();
  clearDirectStoreForTest();
  useComposerChips.setState({ chips: {} });
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
  useUi.setState({ panelOpen: true, panelTab: "bot:U2", drafts: {} });
  useWorkspace.setState({ threads: { "thread-main": parentThread }, missingThreads: {} });
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (input === "/api/crew/threads/thread-main/session") {
      return new Response(JSON.stringify(sessionView), { status: 200 });
    }
    if (input === "/api/crew/threads/thread-main/bots/U2/messages") {
      if (method === "GET") {
        return new Response(JSON.stringify({ thread_id: "thread-main", bot_id: "U2", messages: [] }), { status: 200 });
      }
      posts.push(JSON.parse(String(init?.body ?? "{}")));
      return new Response(JSON.stringify({ code: "not_found", message: "Not found" }), { status: 404 });
    }
    return new Response(JSON.stringify({ code: "not_found", message: "Not found" }), { status: 404 });
  }));
  vi.spyOn(sse, "followThread").mockImplementation((_id, captured) => {
    handlers = captured;
    captured.onStatus("live");
    return () => undefined;
  });
  vi.spyOn(api, "thread").mockResolvedValue(workerThread);
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  clearBotTranscriptCacheForTest();
  clearDirectStoreForTest();
});

function emitReply() {
  act(() => {
    handlers?.onEvents([
      wire(1, { type: "RUN_STARTED", threadId: "worker-t-1", runId: "run-1" }),
      wire(2, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
      wire(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: replyText }),
      wire(4, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
      wire(5, { type: "RUN_FINISHED", threadId: "worker-t-1", runId: "run-1", outcome: { type: "success" } }),
    ]);
  });
}

describe("Quote to {bot} in a direct bot pane", () => {
  it("quotes the bot's own reply into its own direct draft beside existing text, focuses it, and never sends", async () => {
    const user = userEvent.setup();
    setDirectDraft(draftKey, "Existing typed text stays");
    useComposerChips.setState({ chips: { "thread-main": [{ id: "c1", kind: "citation", threadId: "thread-main", text: "Chief citation stays" }] } });
    useUi.setState({ panelOpen: true, panelTab: "bot:U2", drafts: { "thread-main": "Chief draft stays" } });
    render(<BotSessionPanel bot={makeBot("executing")} threadId="thread-main" projectId="proj-1" />);
    emitReply();
    // The existing direct draft is shown word for word and the composer is focused only after the quote click.
    await waitFor(() => expect(screen.getByRole("textbox")).toHaveValue("Existing typed text stays"));
    expect(screen.getByRole("textbox")).not.toHaveFocus();
    await user.click(screen.getByRole("button", { name: "More actions" }));
    const quoteButton = await screen.findByRole("menuitem", { name: "Quote to U2" });
    expect(quoteButton).toBeVisible();
    expect(screen.getByRole("menuitem", { name: "Quote to Chief" })).toBeVisible();
    await user.click(quoteButton);

    const quote = getDirectQuote(quoteKey);
    expect(quote).toMatchObject({
      authorId: "U2", authorName: "U2", authorRole: "Builder", at: replyAt, text: replyText,
    });
    expect(screen.getByText(quoteChipHeader(quote!))).toBeVisible();
    expect(screen.getByText(`“${replyText}”`)).toBeVisible();
    expect(screen.getByRole("button", { name: "Remove quote" })).toBeVisible();
    expect(screen.getByRole("textbox")).toHaveValue("Existing typed text stays");
    expect(getDirectDraft(draftKey)).toBe("Existing typed text stays");
    await waitFor(() => expect(screen.getByRole("textbox")).toHaveFocus());

    // The quote is addressed to U2 only: the Chief draft and its citations are untouched, and nothing was sent.
    expect(posts).toHaveLength(0);
    expect(useUi.getState().drafts["thread-main"]).toBe("Chief draft stays");
    expect(useComposerChips.getState().chips["thread-main"]).toEqual([
      { id: "c1", kind: "citation", threadId: "thread-main", text: "Chief citation stays" },
    ]);
    expect(useUi.getState().panelTab).toBe("bot:U2");

    await user.click(screen.getByRole("button", { name: "Remove quote" }));
    expect(screen.queryByText(quoteChipHeader(quote!))).toBeNull();
    expect(screen.getByRole("textbox")).toHaveValue("Existing typed text stays");
    expect(getDirectQuote(quoteKey)).toBeNull();
    expect(posts).toHaveLength(0);
  });

  it("refuses honestly on a retired bot pane: the same alert, no insertion and the draft untouched", async () => {
    const user = userEvent.setup();
    setDirectDraft(draftKey, "Existing typed text stays");
    render(<BotSessionPanel bot={makeBot("retired")} threadId="thread-main" projectId="proj-1" />);
    emitReply();
    // A retired session has no direct composer; its read-only state is already honest.
    expect(screen.getByText(/Retired · read-only/)).toBeVisible();
    expect(screen.queryByRole("textbox")).toBeNull();
    await user.click(screen.getByRole("button", { name: "More actions" }));
    const quoteButton = await screen.findByRole("menuitem", { name: "Quote to U2" });
    await user.click(quoteButton);
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(
      "Couldn’t quote to U2: this bot isn’t available in this conversation. Your draft was not changed.",
    );
    expect(getDirectQuote(quoteKey)).toBeNull();
    expect(getDirectDraft(draftKey)).toBe("Existing typed text stays");
    expect(posts).toHaveLength(0);
    expect(useUi.getState().drafts["thread-main"]).toBeUndefined();
  });
});
