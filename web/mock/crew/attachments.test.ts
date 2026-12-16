import { beforeEach, describe, expect, it } from "vitest";
import { createMockApi, type MockApi } from "../api.ts";
import type { DirectAttachmentCapabilities } from "./directAttachments.ts";
import type { DirectBotMessageResponse } from "../../src/generated/DirectBotMessageResponse.ts";
import type { DirectBotMessagesResponse } from "../../src/generated/DirectBotMessagesResponse.ts";

let api: MockApi;
beforeEach(() => {
  api = createMockApi({ stepMs: 0 });
  api.reset("crew-goals");
});

const cap = (thread: string, bot: string) => api.handle("GET", "/api/crew/threads/" + thread + "/bots/" + bot + "/attachments");
const upload = (thread: string, name: string) => api.handle("POST", "/api/threads/" + thread + "/attachments?name=" + encodeURIComponent(name));
const sendBody = (overrides: Record<string, unknown> = {}) => ({
  project_id: "p-app", client_message_id: "att-client-1", text: "Review the attached spec", action: "queue", ...overrides,
});
const sent = (body: unknown) => body as DirectBotMessageResponse;

describe("direct attachment capabilities", () => {
  it("offers images only for an image-capable bot and files everywhere, with W2 caps and reason", () => {
    const build = cap("t-done", "build");
    expect(build.status).toBe(200);
    expect(build.body as DirectAttachmentCapabilities).toEqual({
      supported: true, kinds: ["file", "image"], max_count: 10, max_image_bytes: 10_485_760, max_file_bytes: 52_428_800, max_total_bytes: 83_886_080,
    });
    const review = cap("t-done", "review");
    expect(review.status).toBe(200);
    expect(review.body as DirectAttachmentCapabilities).toMatchObject({
      supported: true, kinds: ["file"], max_count: 10, max_image_bytes: 10_485_760, max_file_bytes: 52_428_800, max_total_bytes: 83_886_080,
      reason: "This bot's engine can't take image attachments; files are delivered as readable paths.",
    });
    expect(cap("t-done", "ghost").status).toBe(404);
    expect(cap("t-missing", "build").status).toBe(404);
    api.reset("crew-invoice");
    expect(cap("t-done", "dates").body as DirectAttachmentCapabilities).toMatchObject({ kinds: ["file"] });
    expect(cap("t-done", "build").body as DirectAttachmentCapabilities).toMatchObject({ kinds: ["file", "image"] });
  });
});

describe("direct attachment uploads, snapshots and validation", () => {
  it("keeps realistic upload metadata and snapshots attachments on queued, edited and removed rows", () => {
    const image = upload("t-done", "keyboard-focus.png");
    expect(image.status).toBe(201);
    expect(image.body).toMatchObject({ id: "att-qa-1", thread_id: "t-done", name: "keyboard-focus.png", mime: "image/png", size: 245_760 });
    const log = upload("t-done", "focus-trace.log");
    expect(log.body).toMatchObject({ id: "att-qa-2", name: "focus-trace.log", mime: "text/plain", size: 18_432 });

    const created = api.handle("POST", "/api/crew/threads/t-done/bots/build/messages", sendBody({ attachment_ids: ["att-qa-1", "att-qa-2"] }));
    expect(created.status).toBe(200);
    const message = sent(created.body).message as unknown as { id: string; status: string; attachments: unknown[] };
    expect(message.status).toBe("queued");
    expect(message.attachments).toEqual([
      { id: "att-qa-1", name: "keyboard-focus.png", mime: "image/png", size: 245_760, kind: "image" },
      { id: "att-qa-2", name: "focus-trace.log", mime: "text/plain", size: 18_432, kind: "file" },
    ]);
    const listed = api.handle("GET", "/api/crew/threads/t-done/bots/build/messages").body as DirectBotMessagesResponse;
    expect((listed.messages[0] as unknown as { attachments: unknown[] }).attachments).toHaveLength(2);

    const edited = api.handle("PATCH", "/api/crew/threads/t-done/bots/build/messages/" + message.id, { text: "Review the attached spec again" });
    expect(edited.status).toBe(200);
    expect((sent(edited.body).message as unknown as { attachments: unknown[] }).attachments).toHaveLength(2);

    const removed = api.handle("DELETE", "/api/crew/threads/t-done/bots/build/messages/" + message.id);
    expect(removed.status).toBe(200);
    expect((sent(removed.body).message as unknown as { attachments: unknown[] }).attachments).toHaveLength(2);

    const plain = api.handle("POST", "/api/crew/threads/t-done/bots/build/messages", sendBody({ client_message_id: "att-plain", text: "No attachments here" }));
    expect((sent(plain.body).message as unknown as { attachments: unknown[] }).attachments).toEqual([]);

    // QA/W9 queued sample: keyboard-spec.png is att-qa-3 (composer chip keyboard-focus.png is att-qa-1).
    const spec = upload("t-done", "keyboard-spec.png");
    expect(spec.body).toMatchObject({ id: "att-qa-3", name: "keyboard-spec.png", mime: "image/png", size: 245_760 });
    const queuedSpec = api.handle("POST", "/api/crew/threads/t-done/bots/build/messages", sendBody({
      client_message_id: "att-spec", attachment_ids: ["att-qa-3", "att-qa-2"],
    }));
    expect(queuedSpec.status).toBe(200);
    expect((sent(queuedSpec.body).message as unknown as { attachments: unknown[] }).attachments).toEqual([
      { id: "att-qa-3", name: "keyboard-spec.png", mime: "image/png", size: 245_760, kind: "image" },
      { id: "att-qa-2", name: "focus-trace.log", mime: "text/plain", size: 18_432, kind: "file" },
    ]);
  });

  it("refuses unknown/other-thread ids, unsupported kinds, count and size caps with W2 copies, keeping declined snapshots", () => {
    upload("t-done", "keyboard-focus.png");
    upload("t-done", "focus-trace.log");
    upload("t-tools", "focus-trace.log");
    upload("t-done", "huge-image.png");
    upload("t-done", "huge-file.bin");
    upload("t-done", "large-a.bin");
    upload("t-done", "large-b.bin");
    const attempt = (bot: string, overrides: Record<string, unknown>) => api.handle("POST", "/api/crew/threads/t-done/bots/" + bot + "/messages", sendBody(overrides));

    const unknown = attempt("build", { client_message_id: "att-unknown", attachment_ids: ["nope"] });
    expect(unknown.status).toBe(400);
    expect(unknown.body).toEqual({ code: "invalid_request", message: "That attachment is not ready." });
    // focus-trace.log was uploaded on t-tools, not the parent t-done: other-thread ids are not ready.
    api.reset("crew-goals");
    upload("t-done", "keyboard-focus.png");
    upload("t-tools", "focus-trace.log");
    const otherThread = attempt("build", { client_message_id: "att-other", attachment_ids: ["att-qa-2"] });
    expect(otherThread.status).toBe(400);
    expect(otherThread.body).toEqual({ code: "invalid_request", message: "That attachment is not ready." });

    const kind = attempt("review", { client_message_id: "att-kind", attachment_ids: ["att-qa-1"] });
    expect(kind.status).toBe(422);
    expect(kind.body).toEqual({
      code: "unsupported_attachment_kind",
      message: "This bot's engine can't take image attachments. Attach files instead, or choose a bot that accepts images.",
    });

    const count = attempt("build", { client_message_id: "att-count", attachment_ids: Array.from({ length: 11 }, () => "att-qa-1") });
    expect(count.status).toBe(422);
    expect(count.body).toEqual({ code: "attachment_limit", message: "A direct message can carry up to 10 attachments." });

    upload("t-done", "huge-image.png");
    const hugeImage = attempt("build", { client_message_id: "att-huge-image", attachment_ids: ["att-limit-image"] });
    expect(hugeImage.status).toBe(422);
    expect(hugeImage.body).toEqual({ code: "attachment_limit", message: "Images can be up to 10 MiB." });

    upload("t-done", "huge-file.bin");
    const hugeFile = attempt("build", { client_message_id: "att-huge-file", attachment_ids: ["att-limit-file"] });
    expect(hugeFile.status).toBe(422);
    expect(hugeFile.body).toEqual({ code: "attachment_limit", message: "Files can be up to 50 MiB." });

    upload("t-done", "large-a.bin");
    upload("t-done", "large-b.bin");
    const total = attempt("build", { client_message_id: "att-total", attachment_ids: ["att-total-a", "att-total-b"] });
    expect(total.status).toBe(422);
    expect(total.body).toEqual({ code: "attachment_limit", message: "Attachments in one direct message can total up to 80 MiB." });

    // Steer is text-only: attachments ride a send/queue, so a steer with attachments is refused before enqueue.
    upload("t-done", "focus-trace.log");
    const steer = attempt("build", { client_message_id: "att-steer", attachment_ids: ["att-qa-2"], action: "steer" });
    expect(steer.status).toBe(422);
    expect(steer.body).toEqual({
      code: "attachments_unsupported",
      message: "Attachments can't ride a steer. Send or queue the message instead.",
    });

    // A post-validation decline keeps the attachment snapshot as history (continue with no eligible session).
    const declined = attempt("review", { client_message_id: "att-declined", attachment_ids: ["att-qa-2"], action: "continue" });
    expect(declined.status).toBe(200);
    const message = sent(declined.body).message as unknown as { status: string; reason: string; attachments: unknown[] };
    expect(message.status).toBe("declined");
    expect(message.reason).toContain("no eligible session to continue");
    expect(message.attachments).toEqual([{ id: "att-qa-2", name: "focus-trace.log", mime: "text/plain", size: 18_432, kind: "file" }]);
  });
});
