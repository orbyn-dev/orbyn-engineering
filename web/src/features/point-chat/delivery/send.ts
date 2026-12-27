import { api, ApiFailure } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { getProjectCrewProfile, postThreadChannel } from "../../crew";
import { snapshotRefused, withSnapshotUploads } from "../../snapshot";
import { getDirectAttachmentCapabilities, postDirectBotMessage, rememberInitialThreadMode } from "../../thread";
import { checkDestination, inaccessible, type Destination } from "./destinations";

type Shot = { file: File; source: unknown };
export interface Receipt {
  threadId: string;
  runId?: string;
  botId?: string;
  queued: boolean;
  unconfirmed?: boolean;
  message?: string;
}

function blocked(message = "This destination changed. Choose the conversation again."): never {
  throw new ApiFailure("destination_changed", message, 409);
}

async function resolveThread(target: Destination, shots: readonly { file: { size: number } }[], current: () => boolean) {
  const { kind, botId, projectId, threadId, engine, model } = target;
  const [projects, existing, engines] = await Promise.all([
    api.projects(), threadId ? api.thread(threadId) : null, kind === "bot" ? [] : api.engines(),
  ]);
  if (!projects.some((p) => p.id === projectId && p.trusted && !p.library && !p.scratch)) blocked();
  if (kind !== "new" && (!existing || existing.id !== threadId || existing.project_id !== projectId ||
      inaccessible(existing) || existing.scratch)) blocked();
  if (kind === "channel") {
    if (!useConnection.getState().crewPreview) blocked();
    const profile = await getProjectCrewProfile(projectId);
    if (profile.project_id !== projectId || profile.state !== "ready") blocked("Check Crew setup before sending.");
  }
  if (kind === "bot") {
    if (!botId || !existing || existing.lifecycle?.relation || !useConnection.getState().crewPreview) blocked();
    const [profile, caps] = await Promise.all([
      getProjectCrewProfile(projectId), getDirectAttachmentCapabilities(existing.id, botId),
    ]);
    const compact = (name: string) => name.replace(/\s/g, "").toLowerCase();
    if (profile.roster.some((b) => b.id !== botId && (compact(b.name) === compact(botId) ||
      b.id.toLowerCase() === botId.toLowerCase()))) blocked("This bot’s name is ambiguous. Check Crew setup.");
    if (profile.project_id !== projectId || profile.state !== "ready" ||
      !profile.roster.some((b) => b.enabled && b.id === botId && b.provider === engine && b.model === model)) blocked();
    if (!caps.supported || !caps.kinds.includes("image")) blocked(caps.reason ?? "This bot can’t take images.");
    if (shots.length > caps.max_count || shots.some((s) => s.file.size > caps.max_image_bytes) ||
      shots.reduce((sum, s) => sum + s.file.size, 0) > caps.max_total_bytes) blocked("These images exceed the bot’s attachment limits.");
    return existing;
  }
  if (existing && (existing.engine !== engine || existing.model !== model)) blocked();
  const reason = await checkDestination(target, engines);
  if (reason) blocked(reason);
  if (!current()) blocked();
  if (existing) return existing;
  const selected = target.harness ? `${target.harness.profile_id}:${target.harness.model_id}` : model;
  const created = await api.createThread({ project_id: projectId, engine, model: selected, title: null, worktree: null, skill_profile: null });
  if (created.project_id !== projectId || created.engine !== engine || (selected && created.model !== selected)) blocked();
  // Only a new thread needs an initial mode. Set it before publishing the
  // thread to the workspace, without posting the user's prompt to the router.
  if (!current() || created.active_run) blocked();
  if (useConnection.getState().crewPreview) {
    const decision = await postThreadChannel(created.id, {
      project_id: projectId, text: "", mode: "solo", run_solo_once: false, requires_new_test: false,
    });
    if (decision.thread_id !== created.id || decision.target.kind !== "cos_direct") blocked();
  }
  useWorkspace.getState().putThread(created);
  rememberInitialThreadMode(created.id, "solo");
  return created;
}

async function route(thread: Thread, target: Destination, current: () => boolean) {
  const [latest, approvals, queue] = await Promise.all([api.thread(thread.id), api.pendingApprovals(), api.queue(thread.id)]);
  if (!current() || inaccessible(latest) || latest.id !== thread.id || latest.project_id !== target.projectId ||
    latest.model !== thread.model || latest.engine !== thread.engine) blocked();
  if (target.harness && await checkDestination(target)) blocked();
  if (latest.active_run?.state === "awaiting_approval" || approvals.some((a) => a.thread_id === thread.id)) {
    blocked("Review the pending request in the conversation first.");
  }
  if (queue.some((item) => item.held)) blocked("Resume the paused queue in the conversation first.");
  // Existing conversations keep their persisted mode. Admission and promotion
  // compare it to the reviewed audience without modifying the running agent.
  if (target.kind === "channel") {
    if (!useConnection.getState().crewPreview) blocked();
    const profile = await getProjectCrewProfile(target.projectId);
    if (profile.project_id !== target.projectId || profile.state !== "ready") blocked();
  }
  if (target.kind === "new" && (latest.active_run || queue.length)) blocked();
  return Boolean(latest.active_run || queue.length);
}

// Keep the admission request separate from the capture closure. A replay must
// neither retain pixels and AX text nor run a second thread creation/upload.
interface Admission {
  target: Destination; prompt: string; ids: string[]; threadId: string;
  key: string; queued: boolean; includeText: boolean; sizes: number[];
}

async function submit({ target, prompt, ids, key, threadId, queued }: Admission): Promise<Receipt> {
  const { botId } = target;
  const admission = { key, expectedHarness: target.harness, mode: target.kind === "channel" ? "team" as const : "solo" as const };
  if (botId) {
    const { message } = await postDirectBotMessage(threadId, botId, {
      project_id: target.projectId, client_message_id: key, text: prompt, action: "send", attachment_ids: ids,
    });
    if (message.status === "declined") blocked(message.reason ?? "This bot declined the message.");
    return { threadId, botId, unconfirmed: message.status === "uncertain", queued: message.status === "queued", message: message.status === "uncertain"
      ? "Delivery is unconfirmed. Check the bot conversation." : "Open the bot conversation to follow the reply." };
  }
  if (queued) {
    await api.enqueue(threadId, prompt, ids, admission);
    return { threadId, queued };
  }
  const run = await api.startRun(threadId, prompt, ids, {}, admission);
  return { threadId, queued, runId: run.id };
}

async function replayAdmission(request: Admission, current: () => boolean) {
  const { target, sizes } = request;
  if (!target.threadId || target.kind === "new" || !current()) blocked();
  await resolveThread(target, sizes.map((size) => ({ file: { size } })), current);
  if (!current()) blocked();
  // Even a 4xx response may be an authorization change before receipt
  // lookup. Never turn a lost prior response into a fresh send.
  return submit(request);
}

function detachedAttempt(request: Admission) {
  let pending: Promise<Receipt> | undefined;
  let finished = false;
  return {
    get uncertain() { return !finished && !pending; },
    send(isCurrent: () => boolean) {
      if (finished) return Promise.reject(new Error("Already delivered."));
      pending ??= replayAdmission(request, () => isCurrent() &&
        (!request.includeText || useUi.getState().snapshotIncludeAccessibility))
        .then((receipt) => {
          finished = true;
          void useWorkspace.getState().refreshThread(receipt.threadId);
          return receipt;
        }).finally(() => { pending = undefined; });
      return pending;
    },
  };
}

export function createDelivery(
  destination: Destination, prompt: string, shots: readonly Shot[], includeText: boolean, stillCurrent: () => boolean,
) {
  const target = { ...destination };
  const batch = shots.map(({ file, source }) => ({ file, source: structuredClone(source) }));
  const key = crypto.randomUUID();
  const current = () => stillCurrent() && (!includeText || useUi.getState().snapshotIncludeAccessibility);
  let replay: Admission | undefined;
  let pending: Promise<Receipt> | undefined;
  let finished = false;

  async function send(): Promise<Receipt> {
    if ((target.kind === "bot") !== Boolean(target.botId) || (target.kind === "new") !== !target.threadId) blocked();
    if (finished || !current() || target.reason || !batch.length || !prompt.trim()) blocked(target.reason);
    if (replay) return replayAdmission(replay, current);
    const thread = await resolveThread(target, batch, current);
    const threadId = thread.id;
    return withSnapshotUploads(threadId, batch, async (ids) => {
      const botId = target.botId;
      let queued = false;
      // Failures before admission still own the uploads and must trigger cleanup.
      try {
        if (botId) await resolveThread(target, batch, current);
        else queued = await route(thread, target, current);
        if (!current()) blocked();
      } catch (error) {
        blocked(error instanceof ApiFailure ? error.message : "Couldn’t check the destination.");
      }
      const request: Admission = { key, ids: [...ids], threadId, prompt, queued, includeText,
        target: { ...target, kind: target.kind === "new" ? "solo" : target.kind, threadId, model: botId ? target.model : thread.model },
        sizes: batch.map((item) => item.file.size) };
      try {
        return await submit(request);
      } catch (error) {
        if (!snapshotRefused(error)) replay = request;
        throw error;
      }
    }, current, includeText);
  }

  return {
    detachReplay() {
      if (!replay || pending || finished) return undefined;
      finished = true;
      return detachedAttempt(replay);
    },
    get uncertain() { return Boolean(replay && !finished && !pending); },
    send() {
      pending ??= send().then((receipt) => {
        finished = true;
        void useWorkspace.getState().refreshThread(receipt.threadId);
        return receipt;
      }).catch((error: unknown) => {
        if (!replay) finished = true;
        throw error;
      }).finally(() => { pending = undefined; });
      return pending;
    },
  };
}
