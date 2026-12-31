import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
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
  getDirectAttachments,
  reloadDirectStoreForTest,
  setDirectQuote,
  type DirectQuote,
} from "../directStore";
import { directQuoteBlock, directQuoteKey, quoteChipHeader } from "../directQuote";
import { directAttachmentKey } from "../attachments/directAttachments";
import { clearAttachmentShelvesForTest } from "../../../composer/attachments/useAttachmentShelf";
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
      if (method === "GET") return json({ thread_id: "lead", bot_id: "U2", messages: serverMessages });
      const body = JSON.parse(String(init?.body ?? "{}")) as PostRecord["body"];
      posts.push({ body });
      const response = await postHandler(body);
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
  clearAttachmentShelvesForTest();
  useComposerChips.setState({ chips: {} });
  useUi.setState({ panelOpen: true, panelTab: "bot:U2", drafts: {} });
  useWorkspace.setState({ threads: { lead: parent }, missingThreads: {} });
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  clearDirectStoreForTest();
  clearAttachmentShelvesForTest();
});

function setup(props: Partial<DirectComposerProps> = {}) {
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
  return { ...view, onStop, onRefreshBots, onSent };
}

const textbox = () => screen.getByRole("textbox") as HTMLTextAreaElement;
  describe("direct attachments", () => {
    const attachmentKey = directAttachmentKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U2" });
    const attachmentInput = () => screen.getByLabelText("Attach files", { selector: "input" }) as HTMLInputElement;
    const sized = (name: string, type: string, size: number) => {
      const file = new File(["x"], name, { type });
      Object.defineProperty(file, "size", { value: size });
      return file;
    };

    it("attaches a file with name, size and kind, removes only that chip and never sends by itself", async () => {
      const user = userEvent.setup();
      setup();
      await user.type(textbox(), "See the attached trace.");
      expect(screen.getByRole("button", { name: "Attach files" })).toBeVisible();
      await user.upload(attachmentInput(), sized("focus-trace.log", "text/plain", 18_432));
      expect(await screen.findByText("focus-trace.log")).toBeInTheDocument();
      expect(screen.getByText("File · 18 KB")).toBeInTheDocument();
      await waitFor(() => expect(getDirectAttachments(attachmentKey)).toEqual([
        { id: "att-1", name: "focus-trace.log", mime: "text/plain", size: 18_432, kind: "file" },
      ]));
      expect(posts).toHaveLength(0);
      expect(textbox().value).toBe("See the attached trace.");
      await user.click(screen.getByRole("button", { name: "Remove focus-trace.log" }));
      await waitFor(() => expect(screen.queryByText("focus-trace.log")).toBeNull());
      await waitFor(() => expect(getDirectAttachments(attachmentKey)).toEqual([]));
      expect(posts).toHaveLength(0);
    });

    it("sends attachment_ids only on the explicit Send, then clears the chips with the text", async () => {
      const user = userEvent.setup();
      const { onSent } = setup();
      await user.type(textbox(), "See attached.");
      await user.upload(attachmentInput(), sized("focus-trace.log", "text/plain", 18_432));
      expect(await screen.findByText("focus-trace.log")).toBeInTheDocument();
      expect(posts).toHaveLength(0);
      await user.click(screen.getByRole("button", { name: "Send to U2" }));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(posts[0]!.body).toMatchObject({ text: "See attached.", action: "send", attachment_ids: ["att-1"] });
      expect(onSent).toHaveBeenCalledWith("See attached.");
      await waitFor(() => expect(screen.queryByText("focus-trace.log")).toBeNull());
      await waitFor(() => expect(getDirectAttachments(attachmentKey)).toEqual([]));
      expect(textbox().value).toBe("");
    });

    it("keeps a quote, an image chip and typed text together and sends the quote block plus attachment_ids", async () => {
      const user = userEvent.setup();
      const quote: DirectQuote = {
        authorId: "U2", authorName: "U2", authorRole: "Builder", at: "2026-12-16T10:41:00Z",
        text: "The keyboard check passes after the dialog fix. The trace is attached.",
      };
      const quoteKey = directQuoteKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U2" });
      setup();
      await user.type(textbox(), "Focus the dialog when it opens.");
      act(() => setDirectQuote(quoteKey, quote));
      await user.upload(attachmentInput(), sized("keyboard-spec.png", "image/png", 245_760));
      expect(await screen.findByText("keyboard-spec.png")).toBeInTheDocument();
      expect(screen.getByText("Image · 240 KB")).toBeInTheDocument();
      expect(screen.getByText(quoteChipHeader(quote))).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Remove quote" })).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Remove keyboard-spec.png" })).toBeInTheDocument();
      expect(textbox().value).toBe("Focus the dialog when it opens.");
      expect(posts).toHaveLength(0);
      await user.click(screen.getByRole("button", { name: "Send to U2" }));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(posts[0]!.body.text).toBe(`${directQuoteBlock(quote)}\n\nFocus the dialog when it opens.`);
      expect(posts[0]!.body.attachment_ids).toEqual(["att-1"]);
      await waitFor(() => expect(screen.queryByText("keyboard-spec.png")).toBeNull());
      expect(screen.queryByText(quoteChipHeader(quote))).toBeNull();
      expect(textbox().value).toBe("");
    });

    it("keeps attachments with their recipient and bot: switching to Ask Chief hides them, switching back restores them, and the Chief draft is untouched", async () => {
      const user = userEvent.setup();
      setup();
      await user.type(textbox(), "Direct draft text");
      await user.upload(attachmentInput(), sized("keyboard-spec.png", "image/png", 245_760));
      expect(await screen.findByText("keyboard-spec.png")).toBeInTheDocument();
      expect(screen.getByText("Files stay with this draft when you switch recipients.")).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Ask Chief instead" }));
      expect(screen.queryByText("keyboard-spec.png")).toBeNull();
      expect(screen.queryByLabelText("Attach files", { selector: "input" })).toBeNull();
      expect(textbox().value).toBe("");
      expect(getDirectAttachments(attachmentKey)).toEqual([
        { id: "att-1", name: "keyboard-spec.png", mime: "image/png", size: 245_760, kind: "image" },
      ]);
      expect(useUi.getState().drafts.lead).toBeUndefined();
      await user.click(screen.getByRole("button", { name: "Message U2" }));
      expect(screen.getByText("keyboard-spec.png")).toBeInTheDocument();
      expect(textbox().value).toBe("Direct draft text");
      expect(posts).toHaveLength(0);
      // Another bot's key is separate: the same file name in U3's composer would not reuse U2's shelf.
      expect(directAttachmentKey({ projectId: "p1", parentThreadId: "lead", recipient: "direct", botId: "U3" })).not.toBe(attachmentKey);
    });

    it("refuses an unsupported kind before uploading, using W2's server reason verbatim, and preserves text and existing chips", async () => {
      const user = userEvent.setup();
      const reason = "This bot's engine can't take image attachments; files are delivered as readable paths.";
      setup({ attachmentCapability: { supported: true, kinds: ["file"], max_count: 10, max_image_bytes: 10_485_760, max_file_bytes: 52_428_800, max_total_bytes: 83_886_080, reason } });
      await user.type(textbox(), "Text stays");
      await user.upload(attachmentInput(), sized("keyboard-spec.png", "image/png", 245_760));
      expect(await screen.findByRole("alert")).toHaveTextContent(`Images can’t be sent to U2: ${reason}`);
      expect(uploads).toEqual([]);
      expect(screen.queryByText("keyboard-spec.png")).toBeNull();
      expect(textbox().value).toBe("Text stays");
      expect(posts).toHaveLength(0);
      expect(screen.getByRole("button", { name: "Send to U2" })).toBeEnabled();
      // A file is still accepted by the same file-only bot.
      await user.upload(attachmentInput(), sized("notes.md", "text/markdown", 1024));
      expect(await screen.findByText("notes.md")).toBeInTheDocument();
      expect(screen.getByText("File · 1 KB")).toBeInTheDocument();
      expect(uploads).toEqual(["notes.md"]);
    });

    it("enforces W2's count, image-size and total caps client-side with the server copy, before uploading", async () => {
      const user = userEvent.setup();
      const caps = { supported: true, kinds: ["file", "image"] as ("file" | "image")[], max_count: 2, max_image_bytes: 10_485_760, max_file_bytes: 52_428_800, max_total_bytes: 83_886_080 };
      setup({ attachmentCapability: caps });
      await user.type(textbox(), "Text stays");
      await user.upload(attachmentInput(), sized("first.log", "text/plain", 1024));
      expect(await screen.findByText("first.log")).toBeInTheDocument();
      await user.upload(attachmentInput(), sized("second.log", "text/plain", 1024));
      expect(await screen.findByText("second.log")).toBeInTheDocument();
      await user.upload(attachmentInput(), sized("third.log", "text/plain", 1024));
      expect(await screen.findByRole("alert")).toHaveTextContent("A direct message can carry up to 2 attachments.");
      await user.upload(attachmentInput(), sized("huge.png", "image/png", 11 * 1024 * 1024));
      expect(screen.getByRole("alert")).toHaveTextContent("Images can be up to 10 MiB.");
      expect(screen.queryByText("third.log")).toBeNull();
      expect(screen.queryByText("huge.png")).toBeNull();
      expect(uploads).toEqual(["first.log", "second.log"]);
      expect(textbox().value).toBe("Text stays");
      expect(posts).toHaveLength(0);
    });

    it("disables the picker and shows the real reason when the bot cannot receive attachments at all", () => {
      setup({ attachmentCapability: { supported: false, kinds: [], max_count: 10, max_image_bytes: 10_485_760, max_file_bytes: 52_428_800, max_total_bytes: 83_886_080, reason: "This bot cannot receive attachments." } });
      expect(screen.getByRole("button", { name: "Attach files" })).toBeDisabled();
      expect(screen.getByRole("button", { name: "Attach files" })).toHaveAttribute("title", "Attachments can’t be sent to U2: This bot cannot receive attachments.");
      expect(screen.getByLabelText("Attach files", { selector: "input" })).toBeDisabled();
      expect(screen.getByText("Attachments can’t be sent to U2: This bot cannot receive attachments.")).toBeInTheDocument();
      expect(posts).toHaveLength(0);
    });

    it("surfaces an upload error with the service's reason and blocks send until the chip is removed or retried", async () => {
      const user = userEvent.setup();
      uploads = [];
      uploadHandler = () => json({ code: "storage_failed", message: "The service couldn’t store this file." }, 500);
      setup();
      await user.type(textbox(), "Keep this draft");
      await user.upload(attachmentInput(), sized("trace-upload.log", "text/plain", 2048));
      expect(await screen.findByText("The service couldn’t store this file.")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Retry trace-upload.log" })).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Send to U2" })).toBeDisabled();
      expect(screen.getAllByRole("alert").map((node) => node.textContent).join(" ")).toContain("An attachment didn’t upload. Retry or remove it before sending.");
      expect(posts).toHaveLength(0);
      uploadHandler = null;
      await user.click(screen.getByRole("button", { name: "Retry trace-upload.log" }));
      await waitFor(() => expect(screen.queryByText("The service couldn’t store this file.")).toBeNull());
      await waitFor(() => expect(screen.getByRole("button", { name: "Send to U2" })).toBeEnabled());
      expect(screen.getByText("trace-upload.log")).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Send to U2" }));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(posts[0]!.body.attachment_ids).toEqual(["att-2"]);
    });

    it("restores uploaded attachments beside the text after a reload and still sends their ids", async () => {
      const user = userEvent.setup();
      const view = setup();
      await user.type(textbox(), "Persisted with a file");
      await user.upload(attachmentInput(), sized("focus-trace.log", "text/plain", 18_432));
      expect(await screen.findByText("focus-trace.log")).toBeInTheDocument();
      await waitFor(() => expect(getDirectAttachments(attachmentKey)).toHaveLength(1));
      expect(JSON.parse(window.localStorage.getItem(DIRECT_DRAFT_STORE_KEY) ?? "null")).toMatchObject({
        v: 1,
        d: { "p1|lead|direct|U2|no-session|no-attempt": "Persisted with a file" },
        a: { [attachmentKey]: [{ id: "att-1", name: "focus-trace.log", mime: "text/plain", size: 18_432, kind: "file" }] },
      });
      view.unmount();
      // Emulate a reload: both the in-window shelf and the store memory are cleared; only localStorage survives.
      clearAttachmentShelvesForTest();
      reloadDirectStoreForTest();
      setup();
      expect(await screen.findByText("focus-trace.log")).toBeInTheDocument();
      expect(screen.getByText("File · 18 KB")).toBeInTheDocument();
      expect(textbox().value).toBe("Persisted with a file");
      expect(screen.queryByRole("button", { name: "Retry focus-trace.log" })).toBeNull();
      expect(uploads).toHaveLength(1);
      await user.click(screen.getByRole("button", { name: "Send to U2" }));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(posts[0]!.body.attachment_ids).toEqual(["att-1"]);
      await waitFor(() => expect(getDirectAttachments(attachmentKey)).toEqual([]));
    });

    it("shows W2's pre-enqueue attachment refusal on a declined row with the snapshot and keeps the draft", async () => {
      const user = userEvent.setup();
      const serverMessage = "This bot's engine can't take image attachments. Attach files instead, or choose a bot that accepts images.";
      postHandler = () => json({ code: "unsupported_attachment_kind", message: serverMessage }, 422);
      setup();
      await user.type(textbox(), "Send with an image.");
      await user.upload(attachmentInput(), sized("keyboard-spec.png", "image/png", 245_760));
      expect(await screen.findByText("keyboard-spec.png")).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Send to U2" }));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(posts[0]!.body.attachment_ids).toEqual(["att-1"]);
      expect(await screen.findByText("Declined · " + serverMessage)).toBeInTheDocument();
      expect(screen.queryByText("Uncertain")).toBeNull();
      const failed = screen.getByText("Send · Send with an image.").closest("[role='listitem']") as HTMLElement;
      expect(within(failed).getByRole("list", { name: "Attachments on the failed message" })).toHaveTextContent("keyboard-spec.png");
      expect(textbox().value).toBe("Send with an image.");
      expect(screen.getByRole("button", { name: "Remove keyboard-spec.png" })).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Remove keyboard-spec.png" }));
      expect(getDirectAttachments(attachmentKey)).toEqual([]);
    });

    it("keeps attachments off the text-only Steer, shows W2's refusal and lets Queue carry them", async () => {
      const user = userEvent.setup();
      setup({ botState: "executing", hasSession: true, workerThreadId: "w2", attemptId: "a2" });
      await user.type(textbox(), "Queue this with the image.");
      await user.upload(attachmentInput(), sized("keyboard-focus.png", "image/png", 245_760));
      expect(await screen.findByText("keyboard-focus.png")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: /Steer U2/ })).toBeNull();
      expect(screen.queryByText("Press Enter to steer U2.")).toBeNull();
      expect(screen.getByRole("button", { name: "Queue for U2" })).toBeEnabled();
      expect(screen.getByRole("button", { name: "Queue for U2" })).toHaveTextContent("Queue");
      expect(screen.getByRole("alert")).toHaveTextContent("Attachments can't ride a steer. Send or queue the message instead.");
      expect(posts).toHaveLength(0);
      await user.click(screen.getByRole("button", { name: "Queue for U2" }));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(posts[0]!.body).toMatchObject({ action: "queue", text: "Queue this with the image.", attachment_ids: ["att-1"] });
      await waitFor(() => expect(screen.queryByText("keyboard-focus.png")).toBeNull());
    });

    it("resets the picker after a count refusal so the exact same refused file uploads after freeing a slot and retains the draft", async () => {
      const user = userEvent.setup();
      const caps = { supported: true, kinds: ["file", "image"] as ("file" | "image")[], max_count: 2, max_image_bytes: 10_485_760, max_file_bytes: 52_428_800, max_total_bytes: 83_886_080 };
      setup({ attachmentCapability: caps });
      const picker = attachmentInput();
      const refused = sized("third.log", "text/plain", 1024);
      await user.type(textbox(), "Keep this draft text");
      await user.upload(picker, sized("first.log", "text/plain", 1024));
      expect(await screen.findByText("first.log")).toBeInTheDocument();
      await user.upload(picker, sized("second.log", "text/plain", 1024));
      expect(await screen.findByText("second.log")).toBeInTheDocument();
      await user.upload(picker, refused);
      expect(await screen.findByRole("alert")).toHaveTextContent("A direct message can carry up to 2 attachments.");
      expect(uploads).toEqual(["first.log", "second.log"]);
      expect(picker.value).toBe("");
      expect(picker.files?.length ?? 0).toBe(0);
      expect(textbox().value).toBe("Keep this draft text");

      await user.click(screen.getByRole("button", { name: "Remove first.log" }));
      await waitFor(() => expect(screen.queryByText("first.log")).toBeNull());
      expect(attachmentInput()).toBe(picker);
      await user.upload(picker, refused);
      expect(await screen.findByText("third.log")).toBeInTheDocument();
      expect(uploads).toEqual(["first.log", "second.log", "third.log"]);
      await waitFor(() => expect(getDirectAttachments(attachmentKey).map((item) => item.name)).toEqual(["second.log", "third.log"]));
      expect(screen.queryByRole("alert")).toBeNull();
      expect(picker.value).toBe("");
      expect(textbox().value).toBe("Keep this draft text");
      expect(posts).toHaveLength(0);
    });

    it("resets the picker after aggregate and individual size refusals so re-selecting the same file works once space or capability permits", async () => {
      const user = userEvent.setup();
      const totalCaps = { supported: true, kinds: ["file", "image"] as ("file" | "image")[], max_count: 3, max_image_bytes: 10_485_760, max_file_bytes: 52_428_800, max_total_bytes: 6 };
      const view = setup({ attachmentCapability: totalCaps });
      const picker = attachmentInput();
      const second = sized("second.log", "text/plain", 4);
      await user.type(textbox(), "Size recovery draft");
      await user.upload(picker, sized("first.log", "text/plain", 4));
      expect(await screen.findByText("first.log")).toBeInTheDocument();
      await user.upload(picker, second);
      expect(await screen.findByRole("alert")).toHaveTextContent("Attachments in one direct message can total up to 1 MiB.");
      expect(uploads).toEqual(["first.log"]);
      expect(picker.value).toBe("");
      await user.click(screen.getByRole("button", { name: "Remove first.log" }));
      await waitFor(() => expect(screen.queryByText("first.log")).toBeNull());
      await user.upload(picker, second);
      expect(await screen.findByText("second.log")).toBeInTheDocument();
      expect(uploads).toEqual(["first.log", "second.log"]);
      expect(screen.queryByRole("alert")).toBeNull();
      expect(textbox().value).toBe("Size recovery draft");

      const largePhoto = sized("large.png", "image/png", 11 * 1024 * 1024);
      await user.upload(picker, largePhoto);
      expect(await screen.findByRole("alert")).toHaveTextContent("Images can be up to 10 MiB.");
      expect(uploads).toEqual(["first.log", "second.log"]);
      expect(picker.value).toBe("");

      // Repeating the oversized file while the cap stays 10 MiB still fires change and refuses cleanly.
      await user.upload(picker, largePhoto);
      expect(screen.getByRole("alert")).toHaveTextContent("Images can be up to 10 MiB.");
      expect(uploads).toEqual(["first.log", "second.log"]);
      expect(picker.value).toBe("");

      view.rerender(
        <DirectComposer
          threadId="lead"
          projectId="p1"
          botId="U2"
          botName="U2"
          botState="dormant"
          hasSession={false}
          workerThreadId={null}
          attemptId={null}
          attachmentCapability={{ ...totalCaps, max_image_bytes: 20 * 1024 * 1024, max_total_bytes: 83_886_080 }}
        />,
      );
      expect(attachmentInput()).toBe(picker);
      await user.upload(picker, largePhoto);
      expect(await screen.findByText("large.png")).toBeInTheDocument();
      expect(uploads).toEqual(["first.log", "second.log", "large.png"]);
      expect(screen.queryByRole("alert")).toBeNull();
      expect(textbox().value).toBe("Size recovery draft");
    });

    it("keeps existing attachments, alerts and draft intact on empty or cancelled picker selections", async () => {
      const user = userEvent.setup();
      const caps = { supported: true, kinds: ["file", "image"] as ("file" | "image")[], max_count: 1, max_image_bytes: 10_485_760, max_file_bytes: 52_428_800, max_total_bytes: 83_886_080 };
      setup({ attachmentCapability: caps });
      const picker = attachmentInput();
      const refused = sized("second.log", "text/plain", 1024);
      await user.type(textbox(), "Draft survives cancel");
      await user.upload(picker, sized("first.log", "text/plain", 1024));
      expect(await screen.findByText("first.log")).toBeInTheDocument();
      await user.upload(picker, refused);
      expect(await screen.findByRole("alert")).toHaveTextContent("A direct message can carry up to 1 attachments.");

      fireEvent.change(picker, { target: { files: [] } });
      fireEvent(picker, new Event("cancel"));
      expect(uploads).toEqual(["first.log"]);
      expect(screen.getByText("first.log")).toBeInTheDocument();
      expect(screen.getByRole("alert")).toHaveTextContent("A direct message can carry up to 1 attachments.");
      expect(picker.value).toBe("");
      expect(textbox().value).toBe("Draft survives cancel");
      expect(posts).toHaveLength(0);

      await user.click(screen.getByRole("button", { name: "Remove first.log" }));
      await waitFor(() => expect(screen.queryByText("first.log")).toBeNull());
      await user.upload(picker, refused);
      expect(await screen.findByText("second.log")).toBeInTheDocument();
      expect(uploads).toEqual(["first.log", "second.log"]);
    });

    it("handles partial acceptance in a batch, resets the picker and retries the refused subset without duplicating accepted uploads", async () => {
      const user = userEvent.setup();
      const caps = { supported: true, kinds: ["file", "image"] as ("file" | "image")[], max_count: 2, max_image_bytes: 10_485_760, max_file_bytes: 52_428_800, max_total_bytes: 83_886_080 };
      setup({ attachmentCapability: caps });
      const picker = attachmentInput();
      const second = sized("second.log", "text/plain", 1024);
      const third = sized("third.log", "text/plain", 1024);
      await user.type(textbox(), "Batch draft stays");
      await user.upload(picker, sized("first.log", "text/plain", 1024));
      expect(await screen.findByText("first.log")).toBeInTheDocument();

      await user.upload(picker, [second, third]);
      expect(await screen.findByText("second.log")).toBeInTheDocument();
      expect(screen.queryByText("third.log")).toBeNull();
      expect(screen.getByRole("alert")).toHaveTextContent("A direct message can carry up to 2 attachments.");
      expect(uploads).toEqual(["first.log", "second.log"]);
      expect(picker.value).toBe("");
      expect(textbox().value).toBe("Batch draft stays");

      await user.click(screen.getByRole("button", { name: "Remove first.log" }));
      await waitFor(() => expect(screen.queryByText("first.log")).toBeNull());
      await user.upload(picker, third);
      expect(await screen.findByText("third.log")).toBeInTheDocument();
      expect(uploads).toEqual(["first.log", "second.log", "third.log"]);
      await waitFor(() => expect(getDirectAttachments(attachmentKey).map((item) => item.name)).toEqual(["second.log", "third.log"]));
      expect(screen.queryByRole("alert")).toBeNull();
      expect(textbox().value).toBe("Batch draft stays");
      expect(posts).toHaveLength(0);
    });
  });
