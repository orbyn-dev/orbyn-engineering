import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../../api/types";
import type { DirectBotMessage } from "../../../../../generated/DirectBotMessage";
import type { DirectBotAction } from "../../../../../generated/DirectBotAction";
import type { DirectBotMessageStatus } from "../../../../../generated/DirectBotMessageStatus";
import { useComposerChips } from "../../../../../product/state/composerChipStore";
import { useConnection } from "../../../../../product/state/connection";
import { useUi } from "../../../../../product/state/ui";
import { useWorkspace } from "../../../../../product/state/workspace";
import {
  DIRECT_DRAFT_STORE_KEY,
  clearDirectStoreForTest,
  getDirectDraft,
  getDirectQuote,
  reloadDirectStoreForTest,
  requestDirectComposerFocus,
  setDirectQuote,
  type DirectQuote,
} from "../directStore";
import { directQuoteBlock, directQuoteKey, quoteChipHeader } from "../directQuote";
import { DirectComposer, type DirectComposerProps } from "../DirectComposer";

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

interface PostRecord {
  body: { project_id: string; client_message_id: string; text: string; action: DirectBotAction; attachment_ids?: string[] };
}

let posts: PostRecord[];
let gets: number;
let uploads: string[];
let serverMessages: DirectBotMessage[];
let postHandler: (body: PostRecord["body"]) => Promise<Response> | Response;
let uploadHandler: ((name: string) => Promise<Response> | Response) | null;

function messageFor(body: PostRecord["body"], status: DirectBotMessageStatus, reason: string | null = null): DirectBotMessage {
  return {
    id: "m-" + body.client_message_id,
    thread_id: "lead",
    project_id: "p1",
    bot_id: "U2",
    client_message_id: body.client_message_id,
    action: body.action,
    status,
    attachments: [],
    task_id: null,
    worker_thread_id: null,
    reason,
    created_at: "2026-12-16T10:00:00Z",
    updated_at: "2026-12-16T10:00:00Z",
  };
}

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

beforeEach(() => {
  posts = [];
  gets = 0;
  uploads = [];
  serverMessages = [];
  uploadHandler = null;
  postHandler = (body) => json({ message: messageFor(body, "queued"), replayed: false, delegated_bots: [] });
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (input === "/api/crew/threads/lead/bots/U2/attachments") {
      return json({ supported: true, kinds: ["file", "image"], max_count: 10, max_image_bytes: 10_485_760, max_file_bytes: 52_428_800, max_total_bytes: 83_886_080 });
    }
    if (input.startsWith("/api/threads/lead/attachments")) {
      const name = new URL(input, "http://local").searchParams.get("name") ?? "file";
      uploads.push(name);
      if (uploadHandler) return uploadHandler(name);
      return json({ id: "att-" + uploads.length, thread_id: "lead", name, mime: "", size: 1, created_at: "2026-12-16T10:00:00Z" }, 201);
    }
    if (input === "/api/crew/threads/lead/bots/U2/messages") {
      if (method === "GET") {
        gets += 1;
        return json({ thread_id: "lead", bot_id: "U2", messages: serverMessages });
      }
      const body = JSON.parse(String(init?.body ?? "{}")) as PostRecord["body"];
      posts.push({ body });
      const response = await postHandler(body);
      // The service stores the durable record before answering; the next GET sees it.
      try {
        const parsed = (await response.clone().json()) as { message?: DirectBotMessage };
        if (parsed.message) {
          const stored = parsed.message;
          serverMessages = [...serverMessages.filter((entry) => entry.client_message_id !== stored.client_message_id), stored];
        }
      } catch {
        // Error bodies carry no record.
      }
      return response;
    }
    return json({ code: "not_found", message: "Not found" }, 404);
  }));
  clearDirectStoreForTest();
  useComposerChips.setState({ chips: {} });
  useUi.setState({ panelOpen: true, panelTab: "bot:U2", drafts: {} });
  useWorkspace.setState({ threads: { lead: parent }, missingThreads: {} });
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  clearDirectStoreForTest();
});

function setup(props: Partial<DirectComposerProps> = {}) {
  const user = userEvent.setup();
  const onStop = vi.fn();
  const onRefreshBots = vi.fn();
  const onSent = vi.fn();
  const view = render(
    <DirectComposer
      threadId="lead"
      projectId="p1"
      botId="U2"
      botName="U2"
      botState="dormant"
      hasSession={false}
      workerThreadId={null}
      attemptId={null}
      onStop={onStop}
      onRefreshBots={onRefreshBots}
      onSent={onSent}
      {...props}
    />,
  );
  return { ...view, user, onStop, onRefreshBots, onSent };
}

const textbox = () => screen.getByRole("textbox") as HTMLTextAreaElement;

describe("DirectComposer", () => {
  it("shows the recipient before typing and keeps independent drafts per route", async () => {
    const { user, onSent } = setup();
    expect(screen.getByRole("radio", { name: "Message U2 directly" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: "Ask Chief about U2" })).toHaveAttribute("aria-checked", "false");
    expect(screen.getByText("The Chief won’t take a turn.")).toBeInTheDocument();
    expect(screen.queryByText(/Files stay with this draft/)).toBeNull();
    expect(textbox()).toHaveAccessibleName("Message U2");
    await user.type(textbox(), "hello U2");

    await user.click(screen.getByRole("radio", { name: "Ask Chief about U2" }));
    expect(screen.getByText("Enter adds this to your Chief draft with a reference to U2. Review it before sending.")).toBeInTheDocument();
    expect(screen.queryByText("The Chief won’t take a turn.")).toBeNull();
    expect(screen.queryByText("Your message starts a new session.")).toBeNull();
    expect(textbox()).toHaveAccessibleName("Ask Chief about U2");
    expect(textbox().value).toBe("");
    expect(screen.getByRole("button", { name: "Ask Chief about history" })).toBeInTheDocument();
    await user.type(textbox(), "check the keyboard check");

    await user.click(screen.getByRole("radio", { name: "Message U2 directly" }));
    expect(textbox().value).toBe("hello U2");
    await user.click(screen.getByRole("radio", { name: "Ask Chief about U2" }));
    expect(textbox().value).toBe("check the keyboard check");
    expect(posts).toHaveLength(0);
    expect(onSent).not.toHaveBeenCalled();
  });

  it("tabs once through the recipient group and routes keyboard drafts only to the selected recipient", async () => {
    const { user } = setup();
    const direct = screen.getByRole("radio", { name: "Message U2 directly" });
    const chief = screen.getByRole("radio", { name: "Ask Chief about U2" });
    await user.tab();
    expect(direct).toHaveFocus();
    await user.tab();
    expect(chief).not.toHaveFocus();
    await user.type(textbox(), "bot only");
    direct.focus();
    await user.keyboard("{ArrowRight}");
    expect(chief).toHaveFocus();
    expect(chief).toBeChecked();
    expect(direct).not.toBeChecked();
    expect(screen.getByRole("group", { name: "Ask Chief about U2" })).toBeVisible();
    expect(textbox()).toHaveValue("");
    await user.type(textbox(), "chief only{Enter}");
    expect(useUi.getState().drafts.lead).toBe("chief only");
    expect(posts).toHaveLength(0);
    chief.focus();
    await user.keyboard("{ArrowDown}");
    expect(direct).toHaveFocus();
    await user.keyboard("{ArrowUp}");
    expect(chief).toHaveFocus();
    await user.keyboard("{ArrowLeft}");
    expect(direct).toHaveFocus();
    expect(direct).toBeChecked();
    expect(screen.getByRole("group", { name: "Direct message to U2" })).toBeVisible();
    expect(textbox()).toHaveValue("bot only");
    expect(posts).toHaveLength(0);
    await user.click(textbox());
    await user.keyboard("{Enter}");
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body).toMatchObject({ text: "bot only", action: "send" });
    expect(useUi.getState().drafts.lead).toBe("chief only");
  });

  it("sends one direct message with a durable client id, clears the draft and reports the real acknowledgment", async () => {
    const { user, onSent, onRefreshBots } = setup();
    await user.type(textbox(), "hello U2");
    await user.click(screen.getByRole("button", { name: "Send to U2" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body).toMatchObject({ project_id: "p1", text: "hello U2", action: "send" });
    expect(posts[0]!.body.client_message_id).toMatch(/^cmsg-/);
    await waitFor(() => expect(textbox().value).toBe(""));
    expect(onSent).toHaveBeenCalledWith("hello U2");
    expect(onRefreshBots).toHaveBeenCalled();
    expect(await screen.findAllByText("Queued for U2 · waiting for the bot slot.")).not.toHaveLength(0);
    expect(screen.getByRole("status")).toHaveTextContent("Queued for U2 · waiting for the bot slot.");
    const delivery = screen.getByRole("list", { name: "Delivery status" });
    expect(within(delivery).getByText("Queued")).toBeInTheDocument();
    expect(gets).toBeGreaterThanOrEqual(2);
  });

  it("offers Steer with explicit Queue and Stop while running; Enter matches the visible primary and Stop only targets U2", async () => {
    const { user, onStop } = setup({ botState: "executing", hasSession: true, workerThreadId: "w2", attemptId: "a2" });
    expect(screen.getByRole("button", { name: "Steer U2" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Queue for U2" })).toBeInTheDocument();
    expect(screen.getByText("Press Enter to steer U2.")).toBeInTheDocument();
    await user.type(textbox(), "keep Escape returning focus");
    expect(screen.getByRole("button", { name: "Steer U2" })).toBeEnabled();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.action).toBe("steer");
    expect(posts[0]!.body.text).toBe("keep Escape returning focus");
    await waitFor(() => expect(textbox().value).toBe(""));

    await user.type(textbox(), "queue this too");
    await user.click(screen.getByRole("button", { name: "Queue for U2" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body.action).toBe("queue");

    await user.click(screen.getByRole("button", { name: "Stop U2" }));
    expect(onStop).toHaveBeenCalledTimes(1);
    expect(onStop).toHaveBeenCalledWith("U2");
  });

  it("restores a failed draft when it is still empty and shows the decline with a same-id Retry", async () => {
    postHandler = (body) => json({ message: messageFor(body, "declined", "This bot is paused."), replayed: false, delegated_bots: [] });
    const { user } = setup();
    await user.type(textbox(), "restore me");
    await user.click(screen.getByRole("button", { name: "Send to U2" }));
    await waitFor(() => expect(screen.getByText("Declined · This bot is paused.")).toBeInTheDocument());
    expect(textbox().value).toBe("restore me");
    const row = screen.getByText("Send · restore me").closest("[role='listitem']") as HTMLElement;
    const retry = within(row).getByRole("button", { name: "Retry" });

    postHandler = (body) => json({ message: messageFor(body, "delivered"), replayed: false, delegated_bots: [] });
    await user.click(retry);
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body.client_message_id).toBe(posts[0]!.body.client_message_id);
    expect(posts[1]!.body.text).toBe("restore me");
    await waitFor(() => expect(screen.queryByText("Send · restore me")).toBeNull());
    expect(await screen.findAllByText("Delivered to U2.")).not.toHaveLength(0);
    expect(screen.getByRole("status")).toHaveTextContent("Delivered to U2.");
  });

  it("treats a declined dispatch failure as Not started while keeping a same-id Retry for the retained draft", async () => {
    const reason = "The message was not dispatched: The bot session could not be reached.";
    postHandler = (body) => json({ message: messageFor(body, "declined", reason), replayed: false, delegated_bots: [] });
    const { user } = setup();
    await user.type(textbox(), "start this turn");
    await user.click(screen.getByRole("button", { name: "Send to U2" }));
    await waitFor(() => expect(screen.getByText("Not started")).toBeInTheDocument());
    expect(screen.getByText("Not started · " + reason)).toBeInTheDocument();
    expect(screen.queryByText("Declined")).toBeNull();
    const row = screen.getByText("Send · start this turn").closest("[role='listitem']") as HTMLElement;
    expect(row).toHaveAttribute("data-status", "declined");
    expect(row).toHaveAttribute("data-direct-failure", "not-started");
    const retry = within(row).getByRole("button", { name: "Retry" });

    postHandler = (body) => json({ message: messageFor(body, "delivered"), replayed: false, delegated_bots: [] });
    await user.click(retry);
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body.client_message_id).toBe(posts[0]!.body.client_message_id);
    expect(await screen.findAllByText("Delivered to U2.")).not.toHaveLength(0);
  });

  it("uses the service reason_code for a declined failure and keeps the same-id Retry", async () => {
    const reason = "The message was not dispatched: The bot session could not be reached.";
    postHandler = (body) => {
      const message = { ...messageFor(body, "declined", reason), reason_code: "not_dispatched" };
      return json({ message, replayed: false, delegated_bots: [] });
    };
    const { user } = setup();
    await user.type(textbox(), "code says not started");
    await user.click(screen.getByRole("button", { name: "Send to U2" }));
    await waitFor(() => expect(screen.getByText("Not started")).toBeInTheDocument());
    const row = screen.getByText("Send · code says not started").closest("[role='listitem']") as HTMLElement;
    expect(row).toHaveAttribute("data-status", "declined");
    expect(row).toHaveAttribute("data-direct-failure", "not-started");
    expect(within(row).getByText("Not started · " + reason)).toBeInTheDocument();
    postHandler = (body) => json({ message: messageFor(body, "delivered"), replayed: false, delegated_bots: [] });
    await user.click(within(row).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body.client_message_id).toBe(posts[0]!.body.client_message_id);
  });

  it("keeps newer text typed while a send fails and retains the failed text for retry", async () => {
    let release: ((response: Response) => void) | null = null;
    postHandler = (body) => new Promise<Response>((resolve) => {
      release = (response) => resolve(response);
      void body;
    });
    const { user } = setup();
    await user.type(textbox(), "first message");
    await user.click(screen.getByRole("button", { name: "Send to U2" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    await user.clear(textbox());
    await user.type(textbox(), "newer text");
    await act(async () => {
      release?.(json({ message: messageFor(posts[0]!.body, "declined", "No eligible session."), replayed: false, delegated_bots: [] }));
    });
    await waitFor(() => expect(screen.getByText("Declined · No eligible session.")).toBeInTheDocument());
    expect(textbox().value).toBe("newer text");
    expect(screen.getByText("Send · first message")).toBeInTheDocument();
  });

  it("marks an unanswered request uncertain and retries under the same client id", async () => {
    postHandler = () => Promise.reject(new TypeError("Failed to fetch"));
    const { user } = setup();
    await user.type(textbox(), "did you get this?");
    await user.click(screen.getByRole("button", { name: "Send to U2" }));
    await waitFor(() => expect(screen.getByText(/Retrying uses the same message id/)).toBeInTheDocument());
    expect(textbox().value).toBe("did you get this?");
    expect(screen.getByText("Uncertain")).toBeInTheDocument();
    const row = screen.getByText("Send · did you get this?").closest("[role='listitem']") as HTMLElement;
    postHandler = (body) => json({ message: messageFor(body, "delivered"), replayed: false, delegated_bots: [] });
    await user.click(screen.getByRole("radio", { name: "Ask Chief about U2" }));
    await user.type(textbox(), "did you get this?");
    expect(within(row).queryByRole("button", { name: "Retry" })).toBeNull();
    expect(within(row).getByText("Switch to U2 to retry.")).toBeInTheDocument();
    await user.click(screen.getByRole("radio", { name: "Message U2 directly" }));
    expect(posts).toHaveLength(1);
    await user.click(within(row).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body).toEqual(posts[0]!.body);
    expect(await screen.findAllByText("Delivered to U2.")).not.toHaveLength(0);
    expect(textbox().value).toBe("");
    await user.click(screen.getByRole("radio", { name: "Ask Chief about U2" }));
    expect(textbox().value).toBe("did you get this?");
  });

  it("marks a server uncertain ack and offers Send again with a fresh id", async () => {
    postHandler = (body) => json({ message: messageFor(body, "uncertain", "run admission failed"), replayed: false, delegated_bots: [] });
    const { user } = setup();
    await user.type(textbox(), "maybe delivered");
    await user.click(screen.getByRole("button", { name: "Send to U2" }));
    await waitFor(() => expect(screen.getByText("Uncertain")).toBeInTheDocument());
    expect(screen.getByText("Delivery uncertain · run admission failed")).toBeInTheDocument();
    const row = screen.getByText("Send · maybe delivered").closest("[role='listitem']") as HTMLElement;
    const again = within(row).getByRole("button", { name: "Send again" });
    postHandler = (body) => json({ message: messageFor(body, "delivered"), replayed: false, delegated_bots: [] });
    await user.click(again);
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body.client_message_id).not.toBe(posts[0]!.body.client_message_id);
  });

  it("asks the Chief by carrying an addressed draft and citation into the Chief composer, leaving the bot draft alone", async () => {
    const { user, onSent } = setup({ botState: "executing", hasSession: true, workerThreadId: "w2", attemptId: "a2" });
    await user.click(screen.getByRole("radio", { name: "Message U2 directly" }));
    await user.type(textbox(), "direct draft stays");
    await user.click(screen.getByRole("radio", { name: "Ask Chief about U2" }));
    await user.type(textbox(), "Please check the keyboard check with U2.");
    await user.click(screen.getByRole("button", { name: "Ask Chief about U2" }));
    expect(posts).toHaveLength(0);
    expect(onSent).not.toHaveBeenCalled();
    expect(useComposerChips.getState().chips.lead).toEqual([
      { id: expect.any(String), kind: "citation", threadId: "w2", text: "About U2" },
    ]);
    expect(useUi.getState().drafts.lead).toBe("Please check the keyboard check with U2.");
    expect(await screen.findByText(/Added to your Chief draft/)).toBeInTheDocument();
    expect(getDirectDraft("p1|lead|direct|U2|w2|a2")).toBe("direct draft stays");
    // The chief-route draft is cleared after it lands in the Chief draft.
    expect(textbox().value).toBe("");

    // With no text, the action is the explicit history route.
    expect(screen.getByRole("button", { name: "Ask Chief about history" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Ask Chief about history" }));
    expect(useComposerChips.getState().chips.lead?.[1]).toMatchObject({ kind: "citation", text: "U2 · history" });
  });

  it("keeps a retired session read-only and offers only Ask Chief about history", async () => {
    const { user } = setup({ botState: "retired", hasSession: true });
    expect(screen.getByText(/Retired · read-only/)).toBeInTheDocument();
    expect(screen.queryByText("The Chief won’t take a turn.")).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: "Stop U2" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Ask Chief about history" }));
    expect(useComposerChips.getState().chips.lead).toEqual([
      { id: expect.any(String), kind: "citation", threadId: "lead", text: "U2 · history" },
    ]);
    expect(posts).toHaveLength(0);
  });

  it("keeps the draft and disables sending while offline", async () => {
    useConnection.setState({ offline: true });
    const { user } = setup();
    expect(screen.getByRole("status")).toHaveTextContent("Offline · your message stays in this draft and is not rerouted.");
    expect(screen.getByRole("button", { name: "Send to U2" })).toBeDisabled();
    expect(textbox()).toBeDisabled();
    // The independent drafts still exist when the connection returns.
    await act(async () => {
      useConnection.setState({ offline: false });
    });
    await user.type(textbox(), "write offline then send");
    expect(textbox().value).toBe("write offline then send");
    expect(screen.getByRole("button", { name: "Send to U2" })).toBeEnabled();
  });

  it("continues a paused session instead of offering a send the backend declines", async () => {
    const { user } = setup({ botState: "paused", hasSession: true, workerThreadId: "w2", attemptId: "a2" });
    expect(screen.getByRole("button", { name: "Continue U2" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Steer U2" })).toBeNull();
    expect(textbox()).toHaveAccessibleName("Continue U2");
    await user.type(textbox(), "resume with this");
    await user.click(screen.getByRole("button", { name: "Continue U2" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.action).toBe("continue");
    expect(posts[0]!.body.text).toBe("resume with this");
  });

  it("restores a persisted draft after a simulated page reload and keeps the two recipients isolated", async () => {
    const { user, unmount } = setup();
    await user.type(textbox(), "focus the dialog after reload");
    const key = "p1|lead|direct|U2|no-session|no-attempt";
    expect(JSON.parse(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY) ?? "null")).toMatchObject({ v: 1, d: { [key]: "focus the dialog after reload" } });

    unmount();
    // Emulate a reload: memory is cleared and the stored table is read again.
    reloadDirectStoreForTest();
    setup();
    expect(textbox().value).toBe("focus the dialog after reload");

    await user.click(screen.getByRole("radio", { name: "Ask Chief about U2" }));
    expect(textbox().value).toBe("");
    await user.click(screen.getByRole("radio", { name: "Message U2 directly" }));
    expect(textbox().value).toBe("focus the dialog after reload");
    expect(posts).toHaveLength(0);
  });
  describe("addressed quote beside the direct draft", () => {
    const quote: DirectQuote = {
      authorId: "U2",
      authorName: "U2",
      authorRole: "Builder",
      at: "2026-12-16T10:41:00Z",
      text: "The keyboard check passes after the dialog fix. The trace is attached.",
    };
    const quoteKey = directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U2" });
    const draftKey = "p1|lead|direct|U2|no-session|no-attempt";

    it("shows the quote chip beside existing text, removes only the quote and never sends", async () => {
      const { user } = setup();
      await user.type(textbox(), "Focus the dialog when it opens.");
      act(() => setDirectQuote(quoteKey, quote));
      expect(screen.getByText(quoteChipHeader(quote))).toBeInTheDocument();
      expect(screen.getByText(`“${quote.text}”`)).toBeInTheDocument();
      expect(textbox().value).toBe("Focus the dialog when it opens.");
      expect(posts).toHaveLength(0);
      await user.click(screen.getByRole("button", { name: "Remove quote" }));
      expect(screen.queryByText(quoteChipHeader(quote))).toBeNull();
      expect(textbox().value).toBe("Focus the dialog when it opens.");
      expect(getDirectQuote(quoteKey)).toBeNull();
      expect(getDirectDraft(draftKey)).toBe("Focus the dialog when it opens.");
      expect(posts).toHaveLength(0);
    });

    it("sends the quote above the preserved text only when Send is pressed, then clears both", async () => {
      const { user, onSent } = setup();
      await user.type(textbox(), "Focus the dialog when it opens.");
      act(() => setDirectQuote(quoteKey, quote));
      expect(posts).toHaveLength(0);
      expect(screen.getByRole("button", { name: "Send to U2" })).toBeEnabled();
      await user.click(screen.getByRole("button", { name: "Send to U2" }));
      await waitFor(() => expect(posts).toHaveLength(1));
      const outbound = `${directQuoteBlock(quote)}\n\nFocus the dialog when it opens.`;
      expect(posts[0]!.body).toMatchObject({ project_id: "p1", text: outbound, action: "send" });
      expect(onSent).toHaveBeenCalledWith(outbound);
      await waitFor(() => expect(textbox().value).toBe(""));
      expect(getDirectQuote(quoteKey)).toBeNull();
      expect(getDirectDraft(draftKey)).toBe("");
    });

    it("allows an explicit Send of a quote with no typed text", async () => {
      const { user } = setup();
      act(() => setDirectQuote(quoteKey, quote));
      expect(screen.getByRole("button", { name: "Send to U2" })).toBeEnabled();
      await user.click(screen.getByRole("button", { name: "Send to U2" }));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(posts[0]!.body.text).toBe(directQuoteBlock(quote));
      await waitFor(() => expect(screen.queryByText(quoteChipHeader(quote))).toBeNull());
    });

    it("keeps quotes separated per bot and per recipient and leaves the Chief draft alone", async () => {
      const u3Quote: DirectQuote = { ...quote, authorId: "U3", authorName: "U3", authorRole: "Reviewer", text: "The review is clean." };
      const chiefRouteQuote: DirectQuote = { ...quote, authorId: "chief", authorName: "Chief of Staff", authorRole: null, text: "Chief route text." };
      act(() => {
        setDirectQuote(quoteKey, quote);
        setDirectQuote(directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U3" }), u3Quote);
        setDirectQuote(directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "chief", botId: "U2" }), chiefRouteQuote);
      });
      useComposerChips.setState({ chips: { lead: [{ id: "c1", kind: "citation", threadId: "lead", text: "Chief citation stays" }] } });
      useUi.setState({ drafts: { lead: "Chief draft stays" } });
      const { user } = setup();
      await user.type(textbox(), "U2 direct text");
      expect(screen.getByText(quoteChipHeader(quote))).toBeInTheDocument();
      expect(screen.queryByText(quoteChipHeader(u3Quote))).toBeNull();
      expect(screen.queryByText(quoteChipHeader(chiefRouteQuote))).toBeNull();

      await user.click(screen.getByRole("radio", { name: "Ask Chief about U2" }));
      expect(screen.getByText(quoteChipHeader(chiefRouteQuote))).toBeInTheDocument();
      expect(screen.queryByText(quoteChipHeader(quote))).toBeNull();
      expect(textbox().value).toBe("");

      await user.click(screen.getByRole("radio", { name: "Message U2 directly" }));
      expect(screen.getByText(quoteChipHeader(quote))).toBeInTheDocument();
      expect(textbox().value).toBe("U2 direct text");
      expect(useUi.getState().drafts.lead).toBe("Chief draft stays");
      expect(useComposerChips.getState().chips.lead).toEqual([
        { id: "c1", kind: "citation", threadId: "lead", text: "Chief citation stays" },
      ]);
      expect(posts).toHaveLength(0);
    });

    it("persists the quote beside the typed draft across a reload", async () => {
      const { user, unmount } = setup();
      await user.type(textbox(), "keep my text after reload");
      act(() => setDirectQuote(quoteKey, quote));
      expect(JSON.parse(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY) ?? "null")).toMatchObject({
        v: 1,
        d: { [draftKey]: "keep my text after reload" },
        q: { [quoteKey]: quote },
      });
      unmount();
      reloadDirectStoreForTest();
      setup();
      expect(textbox().value).toBe("keep my text after reload");
      expect(screen.getByText(quoteChipHeader(quote))).toBeInTheDocument();
      expect(getDirectQuote(quoteKey)).toEqual(quote);
      expect(posts).toHaveLength(0);
    });

    it("restores typed text and keeps the chip on a failed quoted send, and Retry sends the same prompt", async () => {
      postHandler = (body) => json({ message: messageFor(body, "declined", "This bot is paused."), replayed: false, delegated_bots: [] });
      const { user } = setup();
      await user.type(textbox(), "retry this with the quote");
      act(() => setDirectQuote(quoteKey, quote));
      await user.click(screen.getByRole("button", { name: "Send to U2" }));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(await screen.findByText("Declined · This bot is paused.")).toBeInTheDocument();
      expect(textbox().value).toBe("retry this with the quote");
      expect(screen.getByText(quoteChipHeader(quote))).toBeInTheDocument();

      postHandler = (body) => json({ message: messageFor(body, "delivered"), replayed: false, delegated_bots: [] });
      await user.click(screen.getByRole("button", { name: "Retry" }));
      await waitFor(() => expect(posts).toHaveLength(2));
      const outbound = `${directQuoteBlock(quote)}\n\nretry this with the quote`;
      expect(posts[1]!.body.text).toBe(outbound);
      expect(posts[1]!.body.client_message_id).toBe(posts[0]!.body.client_message_id);
      await waitFor(() => expect(textbox().value).toBe(""));
      expect(screen.queryByText(quoteChipHeader(quote))).toBeNull();
      expect(getDirectQuote(quoteKey)).toBeNull();
    });

    it("focuses this bot's composer only when a quote request targets it", async () => {
      const view = setup();
      expect(textbox()).not.toHaveFocus();
      act(() => requestDirectComposerFocus("lead", "U2"));
      await waitFor(() => expect(textbox()).toHaveFocus());
      act(() => requestDirectComposerFocus("lead", "U3"));
      expect(textbox()).toHaveFocus();
      view.unmount();
      // A request made before mount (pane was closed) focuses on mount, without sending.
      act(() => requestDirectComposerFocus("lead", "U2"));
      setup();
      await waitFor(() => expect(textbox()).toHaveFocus());
      expect(posts).toHaveLength(0);
    });
  });

});
