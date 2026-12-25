import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { vi } from "vitest";
import type { Thread } from "../../../../api/types";
import type { DirectBotAction } from "../../../../generated/DirectBotAction";
import type { DirectBotMessage } from "../../../../generated/DirectBotMessage";
import type { DirectBotMessageStatus } from "../../../../generated/DirectBotMessageStatus";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { jsonResponse } from "../../composer/support/composerTransport";
import { clearDirectStoreForTest } from "../direct/directStore";
import { DirectComposer, type DirectComposerProps } from "../direct/DirectComposer";

export const directParentThread: Thread = {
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

export interface DirectPostBody {
  project_id: string;
  client_message_id: string;
  text: string;
  action: DirectBotAction;
  attachment_ids?: string[];
}

export interface DirectPostRecord {
  botId: string;
  body: DirectPostBody;
}

export function directMessageFor(
  body: DirectPostBody,
  status: DirectBotMessageStatus,
  botId = "U2",
  reason: string | null = null,
): DirectBotMessage {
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

export const json = (body: unknown, status = 200) => jsonResponse(body, status);

const ATTACHMENT_CAPS = {
  supported: true,
  kinds: ["file", "image"],
  max_count: 10,
  max_image_bytes: 10_485_760,
  max_file_bytes: 52_428_800,
  max_total_bytes: 83_886_080,
};

export function resetDirectComposerStores(): void {
  clearDirectStoreForTest();
  useComposerChips.setState({ chips: {} });
  useUi.setState({ panelOpen: true, panelTab: "bot:U2", drafts: {} });
  useWorkspace.setState({ threads: { lead: directParentThread }, missingThreads: {} });
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
}

export interface DirectFetchOptions {
  onGet?: () => void;
  getMessages: (botId: string) => DirectBotMessage[];
  onPost: (body: DirectPostBody, botId: string) => Promise<Response> | Response;
  onStored?: (message: DirectBotMessage) => void;
  onUpload?: (name: string) => Promise<Response> | Response;
  onMessageRoute?: (method: string, id: string, init?: RequestInit) => Promise<Response> | Response;
}

export function installDirectComposerFetch(options: DirectFetchOptions): void {
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (/^\/api\/crew\/threads\/lead\/bots\/[^/]+\/attachments$/.test(input)) {
      return json(ATTACHMENT_CAPS);
    }
    if (options.onUpload && input.startsWith("/api/threads/lead/attachments")) {
      const name = new URL(input, "http://local").searchParams.get("name") ?? "file";
      return options.onUpload(name);
    }
    const messagesMatch = /^\/api\/crew\/threads\/lead\/bots\/([^/]+)\/messages$/.exec(input);
    if (messagesMatch) {
      const reqBotId = messagesMatch[1]!;
      if (method === "GET") {
        options.onGet?.();
        return json({ thread_id: "lead", bot_id: reqBotId, messages: options.getMessages(reqBotId) });
      }
      const body = JSON.parse(String(init?.body ?? "{}")) as DirectPostBody;
      const response = await options.onPost(body, reqBotId);
      if (response.ok && options.onStored) {
        const parsed = (await response.clone().json()) as { message?: DirectBotMessage };
        if (parsed.message) options.onStored(parsed.message);
      }
      return response;
    }
    const messagePrefix = "/api/crew/threads/lead/bots/U2/messages/";
    if (options.onMessageRoute && input.startsWith(messagePrefix)) {
      const id = decodeURIComponent(input.slice(messagePrefix.length));
      return options.onMessageRoute(method, id, init);
    }
    return json({ code: "not_found", message: "Not found" }, 404);
  }));
  resetDirectComposerStores();
}

export function renderDirectComposer(props: Partial<DirectComposerProps> = {}) {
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

export const directTextbox = () => screen.getByRole("textbox") as HTMLTextAreaElement;
