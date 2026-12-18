//! Mock of the W5 direct human-to-bot message routes: POST send (durable client id and replay),
//! GET the newest 100 rows, PATCH edit and DELETE remove of a queued item. The mock models the
//! durable message rows and the bot's waiting-queue depth; it has no engine drain, so a queued
//! send stays waiting (editable and removable) until the person steers an active bot or removes
//! it. Edit/remove refusals follow the W5 codes (404 not_found, 400 invalid_input, 409 task_busy)
//! and the removal reason/idempotency.

import type { CrewBotConfig } from "../../src/generated/CrewBotConfig.ts";
import type { CrewGlobalSettings } from "../../src/generated/CrewGlobalSettings.ts";
import type { DelegatedBotSummary } from "../../src/generated/DelegatedBotSummary.ts";
import type { DirectBotAction } from "../../src/generated/DirectBotAction.ts";
import type { DirectBotMessage } from "../../src/generated/DirectBotMessage.ts";
import type { DirectBotMessageResponse } from "../../src/generated/DirectBotMessageResponse.ts";
import type { DirectBotMessagesResponse } from "../../src/generated/DirectBotMessagesResponse.ts";
import type { DirectBotMessageStatus } from "../../src/generated/DirectBotMessageStatus.ts";
import type { ProjectCrewProfile } from "../../src/generated/ProjectCrewProfile.ts";
import type { ThreadBotsResponse } from "../../src/generated/ThreadBotsResponse.ts";
import {
  ATTACHMENTS_STEER_MESSAGE, resolveDirectAttachments,
  type DirectAttachmentCapabilities, type DirectBotAttachment, type UploadedAttachment,
} from "./directAttachments.ts";

export interface MockDirectResponse {
  status: number;
  body?: unknown;
}

export interface DirectMessagesHost {
  getThread(threadId: string): ThreadBotsResponse;
  saveThread(threadId: string, page: ThreadBotsResponse): void;
  getProfile(projectId: string): ProjectCrewProfile;
  getSettings(): CrewGlobalSettings;
  getAttachments(): readonly UploadedAttachment[];
  capabilityFor(botId: string, projectId: string): DirectAttachmentCapabilities;
}

interface StoredMessage {
  id: string;
  thread_id: string;
  project_id: string;
  bot_id: string;
  client_message_id: string;
  action: DirectBotAction;
  status: DirectBotMessageStatus;
  prompt: string;
  task_id: string | null;
  worker_thread_id: string | null;
  reason: string | null;
  reason_code?: string | null;
  attachments: DirectBotAttachment[];
  created_at: string;
  updated_at: string;
}

const REMOVED_BEFORE_START = "Removed before it started.";
const MAX_CLIENT_MESSAGE_ID_CHARS = 200;
const MAX_PROMPT_CHARS = 120_000;
const DIRECT_MESSAGES_LIMIT = 100;
const ACTIONS = new Set<DirectBotAction>(["send", "queue", "steer", "continue"]);
const SEND_FIELDS = new Set(["project_id", "client_message_id", "text", "action", "reply_to_task_id", "attachment_ids"]);
const EDIT_FIELDS = new Set(["text"]);
const ACTIVE_STATES = new Set(["executing", "acquiring", "compacting"]);
const WORKING_STATES = new Set(["executing", "acquiring", "compacting", "queued", "paused"]);

function invalid(message: string): MockDirectResponse {
  return { status: 400, body: { code: "invalid_input", message } };
}

function notFound(message: string): MockDirectResponse {
  return { status: 404, body: { code: "not_found", message } };
}

function taskBusy(message: string): MockDirectResponse {
  return { status: 409, body: { code: "task_busy", message } };
}

function refusal(status: number, code: string, message: string): MockDirectResponse {
  return { status, body: { code, message } };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function compact(value: string): string {
  return value.trim().replace(/\s+/g, "").toLowerCase();
}

/** Control characters make a client message id invalid (W5 allows 1–200 printable characters). */
function hasControl(value: string): boolean {
  return Array.from(value).some((character) => {
    const code = character.codePointAt(0) ?? 0;
    return code < 0x20 || code === 0x7f;
  });
}

function matchesBot(bot: CrewBotConfig, needle: string): boolean {
  const trimmed = needle.trim();
  if (!trimmed) return false;
  return (
    bot.id.toLowerCase() === trimmed.toLowerCase() ||
    bot.name.toLowerCase() === trimmed.toLowerCase() ||
    compact(bot.name) === compact(trimmed)
  );
}

function checkPrompt(text: unknown): MockDirectResponse | null {
  if (typeof text !== "string") return invalid("Check the direct message fields.");
  if (text.trim() === "") return invalid("Enter a prompt to start a run.");
  if (Array.from(text).length > MAX_PROMPT_CHARS) {
    return invalid(`Messages can be up to ${MAX_PROMPT_CHARS} characters.`);
  }
  return null;
}

function notQueued(stored: StoredMessage): MockDirectResponse {
  const why = stored.status === "accepted"
    ? "This message already started; it can no longer be edited or removed."
    : stored.status === "delivered"
      ? "This message was already delivered; it can no longer be edited or removed."
      : stored.status === "declined"
        ? "This message was already declined; it can no longer be edited or removed."
        : stored.status === "uncertain"
          ? "This message's delivery is uncertain; it can no longer be edited or removed."
          : "This message is no longer waiting in the queue.";
  return taskBusy(why);
}

/** Creates the direct-message state and route handler for one Crew channel mock. */
export function createDirectMessages(host: DirectMessagesHost) {
  const byId = new Map<string, StoredMessage>();
  const byClient = new Map<string, StoredMessage>();
  const order: string[] = [];
  const threadProjects = new Map<string, string>();
  let sequence = 0;

  const clientKey = (threadId: string, botId: string, clientId: string) =>
    `${threadId}\u0000${botId.toLowerCase()}\u0000${clientId}`;

  const botSummary = (page: ThreadBotsResponse, botId: string) =>
    page.bots.find((candidate) => candidate.bot_id.toLowerCase() === botId.toLowerCase());

  const summaryFromBot = (threadId: string, bot: CrewBotConfig, queueDepth: number): DelegatedBotSummary => ({
    thread_id: threadId,
    bot_id: bot.id,
    bot_name: bot.name,
    role: bot.role,
    face_shape: bot.face_shape,
    face_color: bot.face_color,
    state: "queued",
    status_label: "Queued",
    active_task_id: null,
    queue_depth: queueDepth,
    worker_thread_id: null,
  });

  const wireMessage = (stored: StoredMessage, page: ThreadBotsResponse): DirectBotMessage => {
    const summary = botSummary(page, stored.bot_id);
    const waiting =
      stored.status === "queued" &&
      stored.task_id !== null &&
      stored.task_id !== (summary?.active_task_id ?? null);
    return {
      id: stored.id,
      thread_id: stored.thread_id,
      project_id: stored.project_id,
      bot_id: stored.bot_id,
      client_message_id: stored.client_message_id,
      action: stored.action,
      status: stored.status,
      ...(waiting ? { queued_text: stored.prompt } : {}),
      ...(stored.task_id !== null ? { task_id: stored.task_id } : {}),
      ...(stored.worker_thread_id !== null ? { worker_thread_id: stored.worker_thread_id } : {}),
      ...(stored.reason !== null ? { reason: stored.reason } : {}),
      ...(stored.reason_code ? { reason_code: stored.reason_code } : {}),
      attachments: structuredClone(stored.attachments),
      created_at: stored.created_at,
      updated_at: stored.updated_at,
    };
  };

  const response = (stored: StoredMessage, page: ThreadBotsResponse, replayed: boolean): MockDirectResponse => {
    const body: DirectBotMessageResponse = {
      message: wireMessage(stored, page),
      replayed,
      delegated_bots: structuredClone(page.bots),
    };
    return { status: 200, body };
  };

  const commitPage = (threadId: string, page: ThreadBotsResponse) => {
    page.state = page.bots.some((bot) => WORKING_STATES.has(bot.state)) ? "dispatched" : "idle";
    host.saveThread(threadId, page);
  };

  const touch = (stored: StoredMessage, stamp: string) => {
    stored.updated_at = stamp;
  };

  const decline = (
    stored: StoredMessage,
    page: ThreadBotsResponse,
    reason: string,
  ): MockDirectResponse => {
    stored.status = "declined";
    stored.reason = reason;
    touch(stored, new Date().toISOString());
    return response(stored, page, false);
  };

  const queueWaiting = (
    stored: StoredMessage,
    page: ThreadBotsResponse,
    threadId: string,
    bot: CrewBotConfig,
  ) => {
    const summary = botSummary(page, bot.id);
    if (!summary) {
      page.bots.push(summaryFromBot(threadId, bot, 1));
    } else {
      summary.queue_depth += 1;
      if (summary.state === "dormant" || summary.state === "retired" || summary.state === "paused") {
        summary.state = "queued";
        summary.status_label = "Queued";
      }
    }
    stored.status = "queued";
    stored.task_id = `task-direct-${++sequence}`;
    stored.reason = null;
    touch(stored, new Date().toISOString());
    commitPage(threadId, page);
  };

  const removeWaiting = (
    stored: StoredMessage,
    page: ThreadBotsResponse,
    threadId: string,
  ) => {
    const summary = botSummary(page, stored.bot_id);
    if (!summary) return;
    summary.queue_depth = Math.max(0, summary.queue_depth - 1);
    summary.active_task_id = summary.active_task_id ?? null;
    if (
      summary.queue_depth === 0 &&
      !summary.active_task_id &&
      summary.state === "queued"
    ) {
      summary.state = "dormant";
      summary.status_label = "Idle";
    }
    commitPage(threadId, page);
  };

  const findMessage = (threadId: string, botId: string, messageId: string): StoredMessage | undefined => {
    const stored = byId.get(messageId);
    if (!stored || stored.thread_id !== threadId) return undefined;
    if (stored.bot_id.toLowerCase() !== botId.toLowerCase()) return undefined;
    return stored;
  };

  const list = (threadId: string, botId: string): MockDirectResponse => {
    const page = host.getThread(threadId);
    const messages = order
      .map((id) => byId.get(id))
      .filter((stored): stored is StoredMessage =>
        stored !== undefined && stored.thread_id === threadId && stored.bot_id === botId,
      )
      .slice(-DIRECT_MESSAGES_LIMIT)
      .map((stored) => wireMessage(stored, page));
    const body: DirectBotMessagesResponse = { thread_id: threadId, bot_id: botId, messages };
    return { status: 200, body };
  };

  const send = (threadId: string, botIdRaw: string, raw: unknown): MockDirectResponse => {
    if (!isRecord(raw)) return invalid("Check the direct message fields.");
    if (Object.keys(raw).some((key) => !SEND_FIELDS.has(key))) {
      return invalid("Check the direct message fields.");
    }
    const projectId = typeof raw.project_id === "string" ? raw.project_id.trim() : "";
    if (!projectId) return invalid("project_id must not be empty.");
    const clientRaw = typeof raw.client_message_id === "string" ? raw.client_message_id.trim() : "";
    if (
      !clientRaw ||
      Array.from(clientRaw).length > MAX_CLIENT_MESSAGE_ID_CHARS ||
      hasControl(clientRaw)
    ) {
      return invalid("A client message id must be 1 to 200 printable characters.");
    }
    if (raw.reply_to_task_id !== undefined && raw.reply_to_task_id !== null) {
      return invalid("Replying to a specific task is not available for direct bot messages yet.");
    }
    const actionRaw = raw.action === undefined ? "send" : raw.action;
    if (typeof actionRaw !== "string" || !ACTIONS.has(actionRaw as DirectBotAction)) {
      return invalid("Check the direct message fields.");
    }
    const action = actionRaw as DirectBotAction;
    const promptError = checkPrompt(raw.text);
    if (promptError) return promptError;
    const prompt = raw.text as string;
    const attachments = raw.attachment_ids === undefined ? [] : raw.attachment_ids;
    if (!Array.isArray(attachments) || attachments.some((value) => typeof value !== "string")) {
      return invalid("Check the direct message fields.");
    }

    const knownProject = threadProjects.get(threadId);
    if (knownProject !== undefined && knownProject !== projectId) {
      return invalid("Choose the thread's own project.");
    }
    const profile = host.getProfile(projectId);
    const roster = [...profile.roster, ...host.getSettings().default_roster];
    const bot = roster.find((candidate) => matchesBot(candidate, botIdRaw));
    if (!bot) {
      return invalid(`bot '${botIdRaw}' is not enabled or not found in project crew profile`);
    }
    if (bot.id.toLowerCase() === "chief") {
      return invalid("Message the Chief in the parent composer.");
    }
    const attachmentIds = attachments as string[];
    const resolvedAttachments = resolveDirectAttachments(
      attachmentIds, threadId, host.capabilityFor(bot.id, projectId), host.getAttachments(),
    );
    if (!resolvedAttachments.ok) return refusal(resolvedAttachments.status, resolvedAttachments.code, resolvedAttachments.message);
    // W2: steer is text-only; attachments ride a send or queue, never a steer.
    if (action === "steer" && resolvedAttachments.snapshots.length > 0) {
      return refusal(422, "attachments_unsupported", ATTACHMENTS_STEER_MESSAGE);
    }

    const key = clientKey(threadId, bot.id, clientRaw);
    const existing = byClient.get(key);
    const page = host.getThread(threadId);
    if (existing) return response(existing, page, true);
    threadProjects.set(threadId, projectId);

    const stamp = new Date().toISOString();
    const stored: StoredMessage = {
      id: `direct-${++sequence}`,
      thread_id: threadId,
      project_id: projectId,
      bot_id: bot.id,
      client_message_id: clientRaw,
      action,
      status: "queued",
      prompt,
      task_id: null,
      worker_thread_id: null,
      reason: null,
      attachments: resolvedAttachments.snapshots,
      created_at: stamp,
      updated_at: stamp,
    };
    byId.set(stored.id, stored);
    byClient.set(key, stored);
    order.push(stored.id);

    if (!bot.enabled) {
      return decline(stored, page, "This bot is disabled in Project Crew setup.");
    }
    if (profile.state !== "ready") {
      return decline(
        stored,
        page,
        "Project Crew setup is not ready. Confirm the project setup before messaging a bot.",
      );
    }

    const summary = botSummary(page, bot.id);
    if (action === "steer") {
      if (summary && ACTIVE_STATES.has(summary.state) && summary.active_task_id) {
        stored.status = "delivered";
        stored.task_id = summary.active_task_id;
        stored.worker_thread_id = summary.worker_thread_id ?? `worker-direct-${bot.id}`;
        stored.reason = null;
        touch(stored, new Date().toISOString());
        return response(stored, page, false);
      }
      return decline(
        stored,
        page,
        "This bot has no running turn to steer. Queue the message or wait for its turn to finish.",
      );
    }
    if (action === "continue") {
      if (summary?.state === "paused") {
        queueWaiting(stored, page, threadId, bot);
        return response(stored, page, false);
      }
      if (summary && (summary.worker_thread_id || ACTIVE_STATES.has(summary.state))) {
        queueWaiting(stored, page, threadId, bot);
        return response(stored, page, false);
      }
      return decline(
        stored,
        page,
        "This bot has no eligible session to continue. Send a new message instead.",
      );
    }
    if (summary?.state === "paused") {
      return decline(
        stored,
        page,
        "This bot is paused. Use Continue to resume its session, or ask the Chief.",
      );
    }
    if (summary?.state === "retired") {
      return decline(stored, page, "This bot's session is retired and cannot accept messages.");
    }
    queueWaiting(stored, page, threadId, bot);
    return response(stored, page, false);
  };

  const edit = (threadId: string, botId: string, messageId: string, raw: unknown): MockDirectResponse => {
    if (!isRecord(raw) || Object.keys(raw).some((key) => !EDIT_FIELDS.has(key))) {
      return invalid("Check the direct message fields.");
    }
    const stored = findMessage(threadId, botId, messageId);
    if (!stored) return notFound(`direct message ${messageId}`);
    const promptError = checkPrompt(raw.text);
    if (promptError) return promptError;
    if (stored.status !== "queued") return notQueued(stored);
    if (!stored.task_id) {
      return taskBusy("This message is no longer waiting in the queue.");
    }
    stored.prompt = raw.text as string;
    touch(stored, new Date().toISOString());
    const page = host.getThread(threadId);
    return response(stored, page, false);
  };

  const remove = (threadId: string, botId: string, messageId: string): MockDirectResponse => {
    const stored = findMessage(threadId, botId, messageId);
    if (!stored) return notFound(`direct message ${messageId}`);
    const page = host.getThread(threadId);
    if (stored.status === "declined" && stored.reason === REMOVED_BEFORE_START) {
      return response(stored, page, false);
    }
    if (stored.status !== "queued") return notQueued(stored);
    if (!stored.task_id) {
      return taskBusy("This message is no longer waiting in the queue.");
    }
    stored.status = "declined";
    stored.reason = REMOVED_BEFORE_START;
    touch(stored, new Date().toISOString());
    removeWaiting(stored, page, threadId);
    return response(stored, page, false);
  };

  return {
    reset() {
      byId.clear();
      byClient.clear();
      order.length = 0;
      threadProjects.clear();
      sequence = 0;
    },

    rememberThreadProject(threadId: string, projectId: string) {
      if (!threadProjects.has(threadId)) threadProjects.set(threadId, projectId);
    },

    /** Round-26 R16: W10 reason_code rows plus legacy-prefix, free-form and removed rows. */
    seedFailedStartCode() {
      const stamp = new Date().toISOString();
      const base = { thread_id: "t-approval", project_id: "p-app", bot_id: "build", action: "send" as const, prompt: "", worker_thread_id: null, attachments: [], created_at: stamp, updated_at: stamp };
      const rows: StoredMessage[] = [
        { ...base, id: "msg-removed-code", client_message_id: "cmsg-removed-code", status: "declined", task_id: null, reason: "Removed before it started.", reason_code: "removed_before_start" },
        { ...base, id: "msg-freeform", client_message_id: "cmsg-freeform", status: "declined", task_id: null, reason: "Could not resolve the saved model for 'Builder': no unique match." },
        { ...base, id: "msg-legacy-prefix", client_message_id: "cmsg-legacy-prefix", status: "declined", task_id: null, reason: "The message was not dispatched: The bot session could not be reached." },
        { ...base, id: "msg-code-not-dispatched", client_message_id: "cmsg-code-not-dispatched", status: "declined", task_id: null, reason: "The message was not dispatched: The bot session could not be reached.", reason_code: "not_dispatched" },
      ];
      threadProjects.set("t-approval", "p-app");
      for (const row of rows) {
        byId.set(row.id, row);
        byClient.set(clientKey(row.thread_id, row.bot_id, row.client_message_id), row);
        order.push(row.id);
      }
    },

    /** Round-25 R16: one dispatch failure before dispatch and one run-admission failure. */
    seedFailedStart() {
      const stamp = new Date().toISOString();
      const rows: StoredMessage[] = [
        {
          id: "msg-start-uncertain-1", thread_id: "t-approval", project_id: "p-app", bot_id: "build",
          client_message_id: "cmsg-start-uncertain-1", action: "send", status: "uncertain", prompt: "",
          task_id: "task-start-uncertain-1", worker_thread_id: null, reason: "The bot session did not confirm the run.",
          attachments: [{ id: "att-qa-3", name: "keyboard-spec.png", mime: "image/png", size: 9216, kind: "image" }],
          created_at: stamp, updated_at: stamp,
        },
        {
          id: "msg-failed-start-1", thread_id: "t-approval", project_id: "p-app", bot_id: "build",
          client_message_id: "cmsg-failed-start-1", action: "send", status: "declined", prompt: "",
          task_id: null, worker_thread_id: null, reason: "The message was not dispatched: The bot session could not be reached.",
          attachments: [
            { id: "att-qa-1", name: "keyboard-focus.png", mime: "image/png", size: 18432, kind: "image" },
            { id: "att-qa-2", name: "focus-trace.log", mime: "text/plain", size: 2048, kind: "file" },
          ],
          created_at: stamp, updated_at: stamp,
        },
      ];
      threadProjects.set("t-approval", "p-app");
      for (const row of rows) {
        byId.set(row.id, row);
        byClient.set(clientKey(row.thread_id, row.bot_id, row.client_message_id), row);
        order.push(row.id);
      }
    },

    handle(method: string, path: string, body?: unknown): MockDirectResponse | null {
      const listMatch = /^\/api\/crew\/threads\/([^/]+)\/bots\/([^/]+)\/messages$/.exec(path);
      if (listMatch) {
        const threadId = decodeURIComponent(listMatch[1] ?? "");
        const botId = decodeURIComponent(listMatch[2] ?? "");
        if (method === "GET") return list(threadId, botId);
        if (method === "POST") return send(threadId, botId, body);
        return null;
      }
      const oneMatch = /^\/api\/crew\/threads\/([^/]+)\/bots\/([^/]+)\/messages\/([^/]+)$/.exec(path);
      if (oneMatch) {
        const threadId = decodeURIComponent(oneMatch[1] ?? "");
        const botId = decodeURIComponent(oneMatch[2] ?? "");
        const messageId = decodeURIComponent(oneMatch[3] ?? "");
        if (method === "PATCH") return edit(threadId, botId, messageId, body);
        if (method === "DELETE") return remove(threadId, botId, messageId);
        return null;
      }
      return null;
    },
  };
}
