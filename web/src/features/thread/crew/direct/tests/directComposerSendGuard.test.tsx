import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../../api/types";
import type { DirectBotAction } from "../../../../../generated/DirectBotAction";
import type { DirectBotMessage } from "../../../../../generated/DirectBotMessage";
import type { DirectBotMessageStatus } from "../../../../../generated/DirectBotMessageStatus";
import { useComposerChips } from "../../../../../product/state/composerChipStore";
import { useConnection } from "../../../../../product/state/connection";
import { useUi } from "../../../../../product/state/ui";
import { useWorkspace } from "../../../../../product/state/workspace";
import { clearDirectStoreForTest } from "../directStore";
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
  botId: string;
  body: { project_id: string; client_message_id: string; text: string; action: DirectBotAction; attachment_ids?: string[] };
}

let posts: PostRecord[];
let serverMessages: DirectBotMessage[];
let postHandler: (body: PostRecord["body"], botId: string) => Promise<Response> | Response;

function messageFor(body: PostRecord["body"], status: DirectBotMessageStatus, botId: string, reason: string | null = null): DirectBotMessage {
  return {
    id: "m-" + body.client_message_id,
    thread_id: "lead",
    project_id: "p1",
    bot_id: botId,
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
  serverMessages = [];
  postHandler = (body, botId) => json({ message: messageFor(body, "queued", botId), replayed: false, delegated_bots: [] });
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (/^\/api\/crew\/threads\/lead\/bots\/[^/]+\/attachments$/.test(input)) {
      return json({ supported: true, kinds: ["file", "image"], max_count: 10, max_image_bytes: 10_485_760, max_file_bytes: 52_428_800, max_total_bytes: 83_886_080 });
    }
    const messagesMatch = /^\/api\/crew\/threads\/lead\/bots\/([^/]+)\/messages$/.exec(input);
    if (messagesMatch) {
      const reqBotId = messagesMatch[1]!;
      if (method === "GET") {
        return json({ thread_id: "lead", bot_id: reqBotId, messages: serverMessages.filter((entry) => entry.bot_id === reqBotId) });
      }
      const body = JSON.parse(String(init?.body ?? "{}")) as PostRecord["body"];
      posts.push({ botId: reqBotId, body });
      const response = await postHandler(body, reqBotId);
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
      onRefreshBots={onRefreshBots}
      onSent={onSent}
      {...props}
    />,
  );
  return { ...view, user, onRefreshBots, onSent };
}

const textbox = () => screen.getByRole("textbox") as HTMLTextAreaElement;

describe("DirectComposer send guard and scope isolation", () => {
  it("sends only one request on rapid double-click before React re-renders", async () => {
    let resolvePost!: (response: Response) => void;
    postHandler = () => new Promise<Response>((resolve) => {
      resolvePost = resolve;
    });
    const { user } = setup();
    await user.type(textbox(), "send once");
    const sendButton = screen.getByRole("button", { name: "Send to U2" });
    act(() => {
      fireEvent.click(sendButton);
      fireEvent.click(sendButton);
    });
    await waitFor(() => expect(posts).toHaveLength(1));
    await act(async () => {
      resolvePost(json({ message: messageFor(posts[0]!.body, "queued", "U2"), replayed: false, delegated_bots: [] }));
    });
    await waitFor(() => expect(textbox().value).toBe(""));
    expect(posts).toHaveLength(1);
  });

  it("sends only one request on rapid double-Enter before React re-renders", async () => {
    let resolvePost!: (response: Response) => void;
    postHandler = () => new Promise<Response>((resolve) => {
      resolvePost = resolve;
    });
    const { user } = setup();
    await user.type(textbox(), "enter once");
    const field = textbox();
    act(() => {
      fireEvent.keyDown(field, { key: "Enter" });
      fireEvent.keyDown(field, { key: "Enter" });
    });
    await waitFor(() => expect(posts).toHaveLength(1));
    await act(async () => {
      resolvePost(json({ message: messageFor(posts[0]!.body, "queued", "U2"), replayed: false, delegated_bots: [] }));
    });
    await waitFor(() => expect(textbox().value).toBe(""));
    expect(posts).toHaveLength(1);
  });

  it("does not leak a late notice or clear sending state when switching bots mid-send", async () => {
    const resolvers: Record<string, (response: Response) => void> = {};
    postHandler = (_body, botId) => new Promise<Response>((resolve) => {
      resolvers[botId] = resolve;
    });
    const { user, rerender, onSent, onRefreshBots } = setup();
    await user.type(textbox(), "for U2");
    await user.click(screen.getByRole("button", { name: "Send to U2" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.botId).toBe("U2");

    rerender(
      <DirectComposer
        threadId="lead"
        projectId="p1"
        botId="U3"
        botName="U3"
        botState="dormant"
        hasSession={false}
        workerThreadId={null}
        attemptId={null}
        onRefreshBots={onRefreshBots}
        onSent={onSent}
      />,
    );

    await user.type(textbox(), "for U3");
    const sendU3 = screen.getByRole("button", { name: "Send to U3" });
    expect(sendU3).toBeEnabled();
    await user.click(sendU3);
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.botId).toBe("U3");
    expect(screen.getByRole("button", { name: "Send to U3" })).toBeDisabled();

    // Bot A (U2) resolves late while Bot B (U3) is still sending.
    await act(async () => {
      resolvers.U2!(json({ message: messageFor(posts[0]!.body, "queued", "U2"), replayed: false, delegated_bots: [] }));
    });

    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByRole("button", { name: "Send to U3" })).toBeDisabled();
    expect(onSent).not.toHaveBeenCalled();
    expect(onRefreshBots).not.toHaveBeenCalled();

    // Bot B (U3) now resolves cleanly.
    await act(async () => {
      resolvers.U3!(json({ message: messageFor(posts[1]!.body, "queued", "U3"), replayed: false, delegated_bots: [] }));
    });

    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Queued for U3 · waiting for the bot slot."));
    await waitFor(() => expect(textbox().value).toBe(""));
    expect(onSent).toHaveBeenCalledTimes(1);
    expect(onSent).toHaveBeenCalledWith("for U3");
  });

  it("does not clear Bot B sending state when Bot A fails late after switching bots", async () => {
    let rejectU2!: (error: unknown) => void;
    let resolveU3!: (response: Response) => void;
    postHandler = (_body, botId) => new Promise<Response>((resolve, reject) => {
      if (botId === "U2") rejectU2 = reject;
      else resolveU3 = resolve;
    });
    const { user, rerender } = setup();
    await user.type(textbox(), "fail on U2");
    await user.click(screen.getByRole("button", { name: "Send to U2" }));
    await waitFor(() => expect(posts).toHaveLength(1));

    rerender(
      <DirectComposer
        threadId="lead"
        projectId="p1"
        botId="U3"
        botName="U3"
        botState="dormant"
        hasSession={false}
        workerThreadId={null}
        attemptId={null}
      />,
    );

    await user.type(textbox(), "still sending on U3");
    await user.click(screen.getByRole("button", { name: "Send to U3" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(screen.getByRole("button", { name: "Send to U3" })).toBeDisabled();

    await act(async () => {
      rejectU2(new TypeError("Failed to fetch"));
    });

    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByRole("button", { name: "Send to U3" })).toBeDisabled();

    await act(async () => {
      resolveU3(json({ message: messageFor(posts[1]!.body, "queued", "U3"), replayed: false, delegated_bots: [] }));
    });
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Queued for U3 · waiting for the bot slot."));
  });
});
