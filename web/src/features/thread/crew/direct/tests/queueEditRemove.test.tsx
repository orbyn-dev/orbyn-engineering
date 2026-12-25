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
  clearDirectStoreForTest,
  getDirectDraft,
  getDirectFailures,
  currentEdit,
  reloadDirectStoreForTest,
} from "../directStore";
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

interface EditRecord {
  id: string;
  body: { text?: string };
}

let posts: PostRecord[];
let edits: EditRecord[];
let deletes: string[];
let gets: number;
let serverMessages: DirectBotMessage[];
let postHandler: (body: PostRecord["body"]) => Promise<Response> | Response;
let editHandler: (id: string, body: { text?: string }) => Promise<Response> | Response;
let removeHandler: (id: string) => Promise<Response> | Response;

const queuedMessage = (over: Partial<DirectBotMessage> = {}): DirectBotMessage => ({
  id: "m-q1",
  thread_id: "lead",
  project_id: "p1",
  bot_id: "U2",
  client_message_id: "cmsg-q1",
  action: "queue",
  status: "queued",
  attachments: [],
  queued_text: "Original queued prompt",
  task_id: "task-q1",
  worker_thread_id: null,
  reason: null,
  created_at: "2026-12-16T10:00:00Z",
  updated_at: "2026-12-16T10:00:00Z",
  ...over,
});

const isDirectBotMessage = (value: unknown): value is DirectBotMessage =>
  typeof value === "object" && value !== null && "id" in value && typeof (value as { id?: unknown }).id === "string";

const syncStored = async (response: Response): Promise<Response> => {
  if (!response.ok) return response;
  try {
    const parsed = (await response.clone().json()) as { message?: unknown };
    if (isDirectBotMessage(parsed.message)) {
      const stored = parsed.message;
      serverMessages = [...serverMessages.filter((entry) => entry.id !== stored.id), stored];
    }
  } catch {
    // Error bodies carry no record.
  }
  return response;
};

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
  edits = [];
  deletes = [];
  gets = 0;
  serverMessages = [];
  postHandler = (body) => json({ message: messageFor(body, "queued"), replayed: false, delegated_bots: [] });
  editHandler = (id, body) => {
    const existing = serverMessages.find((message) => message.id === id);
    if (!existing) return json({ code: "not_found", message: "That message is no longer available." }, 404);
    const updated: DirectBotMessage = {
      ...existing,
      status: "queued",
      queued_text: body.text ?? existing.queued_text ?? null,
      updated_at: "2026-12-16T10:01:00Z",
    };
    serverMessages = serverMessages.map((message) => (message.id === id ? updated : message));
    return json({ message: updated, replayed: false, delegated_bots: [] });
  };
  removeHandler = (id) => {
    const existing = serverMessages.find((message) => message.id === id);
    if (!existing) return json({ code: "not_found", message: "That message is no longer available." }, 404);
    const updated: DirectBotMessage = {
      ...existing,
      status: "declined",
      reason: "Removed before it started.",
      queued_text: null,
      updated_at: "2026-12-16T10:02:00Z",
    };
    serverMessages = serverMessages.map((message) => (message.id === id ? updated : message));
    return json({ message: updated, replayed: false, delegated_bots: [] });
  };
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (input === "/api/crew/threads/lead/bots/U2/messages") {
      if (method === "GET") {
        gets += 1;
        return json({ thread_id: "lead", bot_id: "U2", messages: serverMessages });
      }
      const body = JSON.parse(String(init?.body ?? "{}")) as PostRecord["body"];
      posts.push({ body });
      const response = await postHandler(body);
      // The service stores the durable record before answering; the next GET sees it.
      if (response.ok) {
        try {
          const parsed = (await response.clone().json()) as { message?: unknown };
          if (isDirectBotMessage(parsed.message)) {
            const stored = parsed.message;
            serverMessages = [...serverMessages.filter((entry) => entry.client_message_id !== stored.client_message_id), stored];
          }
        } catch {
          // Error bodies carry no record.
        }
      }
      return response;
    }
    const messagePrefix = "/api/crew/threads/lead/bots/U2/messages/";
    if (input.startsWith(messagePrefix)) {
      const id = decodeURIComponent(input.slice(messagePrefix.length));
      if (method === "PATCH") {
        const body = JSON.parse(String(init?.body ?? "{}")) as { text?: string };
        edits.push({ id, body });
        return syncStored(await editHandler(id, body));
      }
      if (method === "DELETE") {
        deletes.push(id);
        return syncStored(await removeHandler(id));
      }
      return json({ code: "not_found", message: "Not found" }, 404);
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
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  clearDirectStoreForTest();
});

function setup(props: Partial<DirectComposerProps> = {}) {
  const onStop = vi.fn();
  const onRefreshBots = vi.fn();
  const onSent = vi.fn();
  const composer = (overrides: Partial<DirectComposerProps> = {}) => (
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
      {...overrides}
    />
  );
  const view = render(composer());
  return { ...view, onStop, onRefreshBots, onSent, update: (next: Partial<DirectComposerProps>) => view.rerender(composer(next)) };
}

describe("queued message edit and remove", () => {
  it("offers Edit and Remove only on queued rows still waiting, leaving accepted, delivered, steering, declined and picked-up rows unchanged", async () => {
    serverMessages = [
      queuedMessage({ id: "m-q1", client_message_id: "cmsg-q1", queued_text: "First waiting prompt", action: "queue" }),
      queuedMessage({
        id: "m-q2", client_message_id: "cmsg-q2", queued_text: "Second waiting prompt", action: "send",
        created_at: "2026-12-16T10:01:00Z", updated_at: "2026-12-16T10:01:00Z",
      }),
      queuedMessage({ id: "m-q3", client_message_id: "cmsg-q3", queued_text: null, status: "queued", action: "send" }),
      queuedMessage({ id: "m-a1", client_message_id: "cmsg-a1", queued_text: null, status: "accepted", action: "continue" }),
      queuedMessage({ id: "m-d1", client_message_id: "cmsg-d1", queued_text: null, status: "delivered", action: "steer" }),
      queuedMessage({ id: "m-x1", client_message_id: "cmsg-x1", queued_text: null, status: "declined", reason: "Removed before it started.", action: "queue" }),
    ];
    setup({ botState: "executing", hasSession: true, workerThreadId: "w2", attemptId: "a2" });
    const first = (await screen.findByText("First waiting prompt")).closest("[role='listitem']") as HTMLElement;
    const second = screen.getByText("Second waiting prompt").closest("[role='listitem']") as HTMLElement;
    expect(within(first).getByRole("button", { name: "Edit queued message: First waiting prompt" })).toBeInTheDocument();
    expect(within(first).getByRole("button", { name: "Remove queued message: First waiting prompt" })).toBeInTheDocument();
    expect(within(first).getByText("Queued · not sent · editable")).toBeInTheDocument();
    expect(within(second).getByRole("button", { name: "Edit queued message: Second waiting prompt" })).toBeInTheDocument();
    expect(within(second).getByRole("button", { name: "Remove queued message: Second waiting prompt" })).toBeInTheDocument();

    // Rows that are not still-waiting queued rows keep their existing rendering and offer no queue controls.
    const deliveryList = screen.getByRole("list", { name: "Delivery status" });
    const pickedUp = within(deliveryList).getByText("Send").closest("[role='listitem']") as HTMLElement;
    expect(within(pickedUp).getByText("Queued for U2 · waiting for the bot slot.")).toBeInTheDocument();
    expect(within(pickedUp).queryByRole("button", { name: /queued message/ })).toBeNull();
    const accepted = screen.getByText("Continue").closest("[role='listitem']") as HTMLElement;
    expect(within(accepted).getByText("Accepted for U2 · waiting for the run to start.")).toBeInTheDocument();
    expect(within(accepted).queryByRole("button", { name: /queued message/ })).toBeNull();
    const delivered = screen.getByText("Steer").closest("[role='listitem']") as HTMLElement;
    expect(within(delivered).getByText("Delivered to U2's running turn.")).toBeInTheDocument();
    expect(within(delivered).queryByRole("button", { name: /queued message/ })).toBeNull();
    const declined = screen.getByText("Queue · Removed before it started.").closest("[role='listitem']") as HTMLElement;
    expect(within(declined).getByText("Declined · Removed before it started.")).toBeInTheDocument();
    expect(within(declined).queryByRole("button", { name: /queued message/ })).toBeNull();

    expect(screen.getAllByRole("button", { name: /^Edit queued message:/ })).toHaveLength(2);
    expect(screen.getAllByRole("button", { name: /^Remove queued message:/ })).toHaveLength(2);
    // Park is deferred and must not be faked as a control or copy.
    expect(screen.queryByRole("button", { name: /park/i })).toBeNull();
    expect(screen.queryByText(/park/i)).toBeNull();
    // Single calm Send button (with screen-reader Steer intent) sits alongside the queue controls.
    expect(screen.getByRole("button", { name: "Steer U2" })).toHaveTextContent("Send");
    expect(screen.queryByRole("button", { name: "Queue for U2" })).toBeNull();
  });

  it("renders a failed start honestly: dispatched-failure declined row is Not started with no actions, and run-admission failure stays Uncertain", async () => {
    const reason = "The message was not dispatched: The bot session could not be reached.";
    serverMessages = [
      queuedMessage({
        id: "m-failed-start", client_message_id: "cmsg-fs", queued_text: null, status: "declined", reason, action: "send",
        attachments: [
          { id: "att-qa-1", name: "keyboard-focus.png", mime: "image/png", size: 18432, kind: "image" },
          { id: "att-qa-2", name: "focus-trace.log", mime: "text/plain", size: 2048, kind: "file" },
        ],
      }),
      queuedMessage({
        id: "m-start-uncertain", client_message_id: "cmsg-su", queued_text: null, status: "uncertain",
        reason: "The bot session did not confirm the run.", action: "send", task_id: "task-su",
        attachments: [{ id: "att-qa-3", name: "keyboard-spec.png", mime: "image/png", size: 9216, kind: "image" }],
      }),
    ];
    setup({ botState: "executing", hasSession: true, workerThreadId: "w2", attemptId: "a2" });
    const notStarted = (await screen.findByText("Send · " + reason)).closest("[role='listitem']") as HTMLElement;
    expect(notStarted).toHaveAttribute("data-status", "declined");
    expect(notStarted).toHaveAttribute("data-direct-failure", "not-started");
    expect(within(notStarted).getByText("Not started")).toBeInTheDocument();
    expect(within(notStarted).getByText("Not started · " + reason)).toBeInTheDocument();
    expect(within(notStarted).getByText("keyboard-focus.png")).toBeInTheDocument();
    expect(within(notStarted).getByText("focus-trace.log")).toBeInTheDocument();
    expect(within(notStarted).queryByRole("button")).toBeNull();

    const uncertain = screen.getByText("Delivery uncertain · The bot session did not confirm the run.").closest("[role='listitem']") as HTMLElement;
    expect(uncertain).toHaveAttribute("data-status", "uncertain");
    expect(uncertain).not.toHaveAttribute("data-direct-failure");
    expect(within(uncertain).getByText("Uncertain")).toBeInTheDocument();
    expect(within(uncertain).getByText("Delivery uncertain · The bot session did not confirm the run.")).toBeInTheDocument();
    expect(within(uncertain).getByText("keyboard-spec.png")).toBeInTheDocument();
    expect(within(uncertain).queryByRole("button")).toBeNull();
  });

  it("edits a queued message inline with Save sending PATCH, while the composer draft is untouched", async () => {
    serverMessages = [queuedMessage()];
    const user = userEvent.setup();
    setup();
    const composer = screen.getByRole("textbox") as HTMLTextAreaElement;
    await user.type(composer, "composer draft stays");
    const row = (await screen.findByText("Original queued prompt")).closest("[role='listitem']") as HTMLElement;
    await user.click(within(row).getByRole("button", { name: "Edit queued message: Original queued prompt" }));
    const editor = within(row).getByRole("textbox", { name: "Edit queued message to U2" }) as HTMLTextAreaElement;
    expect(editor.value).toBe("Original queued prompt");
    await user.clear(editor);
    await user.type(editor, "Edited queued prompt");
    expect((currentEdit("p1|lead|direct|U2|no-session|no-attempt", "m-q1")?.text ?? "")).toBe("Edited queued prompt");
    expect(composer.value).toBe("composer draft stays");

    await user.click(within(row).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(edits).toHaveLength(1));
    expect(edits[0]).toEqual({ id: "m-q1", body: { text: "Edited queued prompt" } });
    await waitFor(() => expect(within(row).getByText("Edited queued prompt")).toBeInTheDocument());
    expect(within(row).queryByRole("textbox")).toBeNull();
    expect(within(row).getByRole("button", { name: "Edit queued message: Edited queued prompt" })).toBeInTheDocument();
    expect((currentEdit("p1|lead|direct|U2|no-session|no-attempt", "m-q1")?.text ?? "")).toBe("");
    expect(composer.value).toBe("composer draft stays");
    expect(posts).toHaveLength(0);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps an unsaved queue edit across a reload and clears it on Cancel", async () => {
    serverMessages = [queuedMessage()];
    const user = userEvent.setup();
    const first = setup();
    const row = (await screen.findByText("Original queued prompt")).closest("[role='listitem']") as HTMLElement;
    await user.click(within(row).getByRole("button", { name: /^Edit queued message:/ }));
    await user.clear(within(row).getByRole("textbox"));
    await user.type(within(row).getByRole("textbox"), "Unsaved edit");
    expect((currentEdit("p1|lead|direct|U2|no-session|no-attempt", "m-q1")?.text ?? "")).toBe("Unsaved edit");
    first.unmount();
    reloadDirectStoreForTest();
    setup();
    const rowAgain = (await screen.findByText("Original queued prompt")).closest("[role='listitem']") as HTMLElement;
    await user.click(within(rowAgain).getByRole("button", { name: /^Edit queued message:/ }));
    expect((within(rowAgain).getByRole("textbox") as HTMLTextAreaElement).value).toBe("Unsaved edit");
    await user.click(within(rowAgain).getByRole("button", { name: "Cancel" }));
    expect(within(rowAgain).getByText("Original queued prompt")).toBeInTheDocument();
    expect((currentEdit("p1|lead|direct|U2|no-session|no-attempt", "m-q1")?.text ?? "")).toBe("");
    expect(edits).toHaveLength(0);
  });

  it("surfaces a save refusal without replacing the row: 400 keeps editing, 409 closes it and restores the edited text into an empty draft", async () => {
    serverMessages = [queuedMessage()];
    const user = userEvent.setup();
    editHandler = () => json({ code: "invalid_input", message: "That message could not be saved." }, 400);
    setup();
    const row = (await screen.findByText("Original queued prompt")).closest("[role='listitem']") as HTMLElement;
    await user.click(within(row).getByRole("button", { name: /^Edit queued message:/ }));
    await user.clear(within(row).getByRole("textbox"));
    await user.type(within(row).getByRole("textbox"), "Bad edit");
    await user.click(within(row).getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't save the edit · That message could not be saved.");
    // A refusal refreshes the row from the service; it is never applied optimistically.
    await waitFor(() => expect(gets).toBeGreaterThanOrEqual(2));
    expect(within(row).getByRole("textbox")).toHaveValue("Bad edit");
    expect((currentEdit("p1|lead|direct|U2|no-session|no-attempt", "m-q1")?.text ?? "")).toBe("Bad edit");
    expect(edits).toHaveLength(1);
    await user.click(within(row).getByRole("button", { name: "Cancel" }));
    expect(within(row).getByText("Original queued prompt")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();

    // The message started before Save reached the service: 409, the row refreshes to accepted, and the
    // edited prompt moves into the empty composer draft rather than being dropped.
    editHandler = () => {
      serverMessages = [{ ...queuedMessage(), status: "accepted", queued_text: null, updated_at: "2026-12-16T10:05:00Z" }];
      return json({ code: "task_busy", message: "This message already started or is no longer waiting in the queue." }, 409);
    };
    await user.click(within(row).getByRole("button", { name: /^Edit queued message:/ }));
    await user.clear(within(row).getByRole("textbox"));
    await user.type(within(row).getByRole("textbox"), "Too late edit");
    await user.click(within(row).getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't save the edit · This message already started or is no longer waiting in the queue.");
    await waitFor(() => expect(within(row).queryByRole("textbox")).toBeNull());
    expect(within(row).getByText("Accepted")).toBeInTheDocument();
    expect(within(row).queryByRole("button", { name: /^Edit queued message:/ })).toBeNull();
    expect(screen.getByRole("textbox")).toHaveValue("Too late edit");
    expect(getDirectDraft("p1|lead|direct|U2|no-session|no-attempt")).toBe("Too late edit");
    expect((currentEdit("p1|lead|direct|U2|no-session|no-attempt", "m-q1")?.text ?? "")).toBe("");
    expect(await screen.findByText("Message locked. Your edit is in the original bot draft.")).toBeInTheDocument();
  });

  it.each(["task_busy", "not_found", "poll", "poll during save"] as const)("keeps the bot edit out of Chief after %s", async (cause) => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const user = userEvent.setup();
    serverMessages = [queuedMessage()];
    const view = setup({ hasSession: true, workerThreadId: "w2", attemptId: "a2" });
    const occupied = cause === "not_found";
    if (occupied) await user.type(screen.getByRole("textbox"), "Separate bot draft");
    await user.click(await screen.findByRole("button", { name: /^Edit queued message:/ }));
    const editor = screen.getByLabelText("Edit queued message to U2");
    await user.clear(editor);
    await user.type(editor, "Only for U2");
    await user.click(screen.getByRole("button", { name: "Ask Chief instead" }));
    const chief = screen.getByRole("textbox", { name: "Ask Chief about U2" });
    if (cause === "poll") {
      view.update({ attemptId: "a3" });
      serverMessages = [{ ...queuedMessage(), status: "accepted", queued_text: null }];
      await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
      expect(edits).toHaveLength(0);
    } else {
      let release!: () => void;
      const pending = new Promise<void>((resolve) => { release = resolve; });
      editHandler = async () => {
        await pending;
        return json({ code: occupied ? "not_found" : "task_busy", message: "No longer queued." }, occupied ? 404 : 409);
      };
      await user.click(screen.getByRole("button", { name: "Save" }));
      if (cause === "poll during save") {
        serverMessages = [{ ...queuedMessage(), status: "accepted", queued_text: null }];
        await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
        expect(await screen.findByText("Accepted")).toBeVisible();
      }
      release();
      expect(await screen.findByRole("alert")).toHaveTextContent("No longer queued.");
    }
    await waitFor(() => expect(editor).not.toBeInTheDocument());
    expect(chief).toHaveValue("");
    expect(getDirectDraft("p1|lead|chief|U2|w2|a2")).toBe("");
    expect(getDirectDraft("p1|lead|direct|U2|w2|a3")).toBe("");
    expect(getDirectDraft("p1|lead|direct|U2|w2|a2")).toBe(occupied ? "Separate bot draft" : "Only for U2");
    expect(currentEdit("p1|lead|direct|U2|w2|a2", "m-q1")).toBeUndefined();
    if (occupied) {
      await user.click(screen.getByText("Message locked. View your unsent edit."));
      const recovered = screen.getByRole("textbox", { name: "Unsent bot edit" });
      expect(recovered).toHaveValue("Only for U2");
      expect(recovered).toHaveAttribute("readonly");
      view.update({ attemptId: "a3" });
      expect(recovered).not.toBeInTheDocument();
    } else {
      expect(screen.getByText("Message locked. Your edit is in the original bot draft.")).toBeVisible();
    }
    expect(posts).toHaveLength(0);
  });

  it("removes a queued message with a busy state, shows declined with the removal reason, and retries under the same client id after a reload", async () => {
    serverMessages = [queuedMessage()];
    let releaseRemove!: () => void;
    const gate = new Promise<void>((resolve) => { releaseRemove = resolve; });
    const defaultRemove = removeHandler;
    removeHandler = async (id) => {
      await gate;
      return defaultRemove(id);
    };
    const user = userEvent.setup();
    const first = setup();
    const row = (await screen.findByText("Original queued prompt")).closest("[role='listitem']") as HTMLElement;
    await user.click(within(row).getByRole("button", { name: "Remove queued message: Original queued prompt" }));
    expect(within(row).getByRole("button", { name: "Remove queued message: Original queued prompt" })).toHaveTextContent("Removing…");
    // No optimistic removal before the service answers.
    expect(screen.queryByText(/Removed before it started/)).toBeNull();
    releaseRemove();
    await waitFor(() => expect(deletes).toEqual(["m-q1"]));
    const removedRow = (await screen.findByText("Queue · Original queued prompt")).closest("[role='listitem']") as HTMLElement;
    expect(within(removedRow).getByText("Declined")).toBeInTheDocument();
    expect(within(removedRow).getByText("Declined · Removed before it started.")).toBeInTheDocument();
    expect(serverMessages[0]).toMatchObject({ status: "declined", reason: "Removed before it started.", queued_text: null, task_id: "task-q1" });
    expect(getDirectFailures("lead:U2")).toEqual([{
      key: "cmsg-q1", clientMessageId: "cmsg-q1", text: "Original queued prompt", action: "queue",
      status: "declined", reason: "Removed before it started.", retry: "same-id",
    }]);
    expect(screen.queryByRole("alert")).toBeNull();

    // The removed prompt survives a reload as a persisted declined entry and retries with the same id.
    first.unmount();
    reloadDirectStoreForTest();
    setup();
    const againRow = (await screen.findByText("Queue · Original queued prompt")).closest("[role='listitem']") as HTMLElement;
    expect(within(againRow).getByRole("button", { name: "Retry" })).toBeInTheDocument();
    await user.click(within(againRow).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body).toMatchObject({ client_message_id: "cmsg-q1", text: "Original queued prompt", action: "queue" });
    await waitFor(() => expect(screen.queryByText("Queue · Original queued prompt")).toBeNull());
    expect(getDirectFailures("lead:U2")).toEqual([]);
  });

  it("surfaces a remove conflict and treats an idempotent repeat removal as already removed", async () => {
    const first = queuedMessage({ id: "m-q1", client_message_id: "cmsg-q1", queued_text: "First queued", action: "send" });
    const second = queuedMessage({
      id: "m-q2", client_message_id: "cmsg-q2", queued_text: "Second queued", action: "queue",
      created_at: "2026-12-16T10:01:00Z", updated_at: "2026-12-16T10:01:00Z",
    });
    serverMessages = [first, second];
    removeHandler = (id) => {
      if (id === "m-q1") {
        serverMessages = [{ ...first, status: "accepted", queued_text: null, updated_at: "2026-12-16T10:05:00Z" }, second];
        return json({ code: "task_busy", message: "The message already started; it cannot be removed." }, 409);
      }
      const declined: DirectBotMessage = {
        ...second, status: "declined", reason: "Removed before it started.", queued_text: null, updated_at: "2026-12-16T10:06:00Z",
      };
      serverMessages = [{ ...first, status: "accepted", queued_text: null, updated_at: "2026-12-16T10:05:00Z" }, declined];
      return json({ message: declined, replayed: false, delegated_bots: [] });
    };
    const user = userEvent.setup();
    setup();
    const firstRow = (await screen.findByText("First queued")).closest("[role='listitem']") as HTMLElement;
    await user.click(within(firstRow).getByRole("button", { name: "Remove queued message: First queued" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't remove the queued message · The message already started; it cannot be removed.");
    await waitFor(() => expect(gets).toBeGreaterThanOrEqual(2));
    await waitFor(() => expect(within(firstRow).getByText("Accepted")).toBeInTheDocument());
    expect(within(firstRow).queryByRole("button", { name: /^Remove queued message:/ })).toBeNull();
    // A refusal never records a local declined entry.
    expect(getDirectFailures("lead:U2")).toEqual([]);

    // Another window already removed the second message: DELETE answers 200 with the declined record.
    const secondRow = (await screen.findByText("Second queued")).closest("[role='listitem']") as HTMLElement;
    await user.click(within(secondRow).getByRole("button", { name: "Remove queued message: Second queued" }));
    const removedRow = (await screen.findByText("Queue · Second queued")).closest("[role='listitem']") as HTMLElement;
    expect(within(removedRow).getByText("Declined")).toBeInTheDocument();
    expect(within(removedRow).getByText("Declined · Removed before it started.")).toBeInTheDocument();
    expect(within(removedRow).getByRole("button", { name: "Retry" })).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(getDirectFailures("lead:U2").map((entry) => entry.clientMessageId)).toEqual(["cmsg-q2"]);
  });

  it("shows metadata-only attachment chips on queued, edited, removed and failed rows and keeps them on retry", async () => {
    const user = userEvent.setup();
    const snapshot = [
      { id: "att-1", name: "keyboard-spec.png", mime: "image/png", size: 245_760, kind: "image" },
      { id: "att-2", name: "focus-trace.log", mime: "text/plain", size: 18_432, kind: "file" },
    ];
    serverMessages = [{
      ...queuedMessage({ id: "m-q1", client_message_id: "cmsg-q1", queued_text: "Review the attached spec", action: "queue" }),
      attachments: snapshot,
    } as DirectBotMessage];
    setup();
    const row = (await screen.findByText("Review the attached spec")).closest("[role='listitem']") as HTMLElement;
    const chips = within(row).getByRole("list", { name: "Attachments on the queued message" });
    expect(within(chips).getByText("keyboard-spec.png")).toBeInTheDocument();
    expect(within(chips).getByText("Image · 240 KB")).toBeInTheDocument();
    expect(within(chips).getByText("focus-trace.log")).toBeInTheDocument();
    expect(within(chips).getByText("File · 18 KB")).toBeInTheDocument();
    expect(within(chips).queryByRole("button")).toBeNull();

    // Editing keeps the attachment snapshot on the row and in the inline editor.
    await user.click(within(row).getByRole("button", { name: "Edit queued message: Review the attached spec" }));
    const editor = screen.getByLabelText("Edit queued message to U2");
    expect(within(screen.getByRole("list", { name: "Attachments on this queued message" })).getByText("keyboard-spec.png")).toBeInTheDocument();
    await user.clear(editor);
    await user.type(editor, "Review the attached spec now");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(edits).toHaveLength(1));
    expect(edits[0]!.body.text).toBe("Review the attached spec now");
    const editedRow = (await screen.findByText("Review the attached spec now")).closest("[role='listitem']") as HTMLElement;
    expect(within(editedRow).getByRole("list", { name: "Attachments on the queued message" })).toHaveTextContent("keyboard-spec.png");

    // Removing keeps the snapshot on the declined history row and the local failed entry, with no request.
    await user.click(within(editedRow).getByRole("button", { name: /^Remove queued message:/ }));
    await waitFor(() => expect(deletes).toEqual(["m-q1"]));
    const failed = (await screen.findAllByRole("listitem")).find((item) => item.getAttribute("data-status") === "declined") as HTMLElement;
    const failedChips = within(failed).getByRole("list", { name: "Attachments on the failed message" });
    expect(within(failedChips).getByText("keyboard-spec.png")).toBeInTheDocument();
    expect(within(failedChips).getByText("focus-trace.log")).toBeInTheDocument();
    expect(posts).toHaveLength(0);

    // Retry carries the same attachment ids under the same durable client id.
    postHandler = (body) => json({ message: messageFor(body, "delivered"), replayed: false, delegated_bots: [] });
    await user.click(within(failed).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body.attachment_ids).toEqual(["att-1", "att-2"]);
  });
});
