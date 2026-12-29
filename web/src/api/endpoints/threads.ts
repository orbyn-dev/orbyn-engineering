import { ApiFailure, authHeaders, failureFrom, NETWORK_ERROR, request } from "./transport.ts";
import { sha256Hex } from "./sha256.ts";
import { serviceUrl } from "../origin.ts";
import type { EditQueuedMessage } from "../../generated/EditQueuedMessage";
import type { CrewThreadMode } from "../../generated/CrewThreadMode";
import type { CreateBranch } from "../../generated/CreateBranch";
import type { JjStatus } from "../../generated/JjStatus";
import type { McpAppToolInfo } from "../../generated/McpAppToolInfo";
import type { ResolvedThreadPath } from "../../generated/ResolvedThreadPath";
import type { ResolveThreadPath } from "../../generated/ResolveThreadPath";
import type { RetryPreparation } from "../../generated/RetryPreparation";
import type { RewindResult } from "../../generated/RewindResult";
import type { SessionPlanAssignment } from "../../generated/SessionPlanAssignment";
import type { StartRun } from "../../generated/StartRun";
import type { SteerResult } from "../../generated/SteerResult";
import type { SwitchBranch } from "../../generated/SwitchBranch";
import type { TerminalAnswerYesNo } from "../../generated/TerminalAnswerYesNo";
import type { TerminalAttentionAnswer } from "../../generated/TerminalAttentionAnswer";
import type { TerminalAttentionOpen } from "../../generated/TerminalAttentionOpen";
import type { ThreadBotsResponse } from "../../generated/ThreadBotsResponse";
import type { ThreadSetup } from "../../generated/ThreadSetup";
import type { ThreadTurnTotals } from "../../generated/ThreadTurnTotals";
import type { WorkflowScript } from "../../generated/WorkflowScript";
import type { WorkflowStop } from "../../generated/WorkflowStop";
import type {
  Approval,
  Attachment,
  AttachmentSource,
  BranchInfo,
  Checkpoint,
  CommitInfo,
  CreateThread,
  EngineLimits,
  EngineTools,
  FileDiff,
  GitAction,
  GitActionResult,
  JsonValue,
  Mentions,
  MessageSearch,
  OutsideFile,
  PreviewTab,
  Project,
  QueuedMessage,
  RestorePoint,
  Run,
  RunChanges,
  SearchHit,
  SlashCommand,
  Thread,
  UpdateThread,
} from "../types";

import type { HarnessDestination } from "./harness";

const q = encodeURIComponent;

type Admission = { key: string; mode?: "solo" | "team"; expectedHarness?: HarnessDestination };
const admissionOptions = (admission?: Admission) => admission && {
  headers: { "Idempotency-Key": admission.key, ...(admission.mode ? { "X-Orbyn-Expected-Mode": admission.mode } : {}) },
};

export const threadEndpoints = {
  /** An MCP App's tool call, after the person confirmed it in the host's dialog. */
  mcpAppToolCall: (threadId: string, renderId: string, name: string, args: Record<string, unknown>) =>
    request<unknown>("POST", `/api/threads/${q(threadId)}/mcp-apps/${q(renderId)}/tool-call`, {
      name,
      arguments: args,
      confirmed: true,
    }),
  /** The app's own tool as its server advertises it: name, description and input schema. */
  mcpAppToolInfo: (threadId: string, renderId: string, signal?: AbortSignal) =>
    request<McpAppToolInfo>(
      "GET",
      `/api/threads/${q(threadId)}/mcp-apps/${q(renderId)}/tool-info`,
      undefined,
      signal,
    ),
  /** An MCP App's message, queued as the person's own after they confirmed it. */
  mcpAppMessage: (threadId: string, renderId: string, text: string) =>
    request<QueuedMessage>("POST", `/api/threads/${q(threadId)}/mcp-apps/${q(renderId)}/message`, {
      text,
      confirmed: true,
    }),
  /** An MCP App's latest note for the model, sent with the thread's next turn. */
  pendingMcpAppContext: (threadId: string) =>
    request<{ pending: { render_id: string; note_id: string } | null }>("GET", `/api/threads/${q(threadId)}/mcp-app-context`),
  mcpAppContext: (threadId: string, renderId: string, text: string) =>
    request<{ render_id: string; note_id: string }>("PUT", `/api/threads/${q(threadId)}/mcp-apps/${q(renderId)}/context`, { receipt_text: text }),
  clearFrameContext: (threadId: string, renderId: string, noteId: string) =>
    request<void>("PUT", `/api/threads/${q(threadId)}/mcp-apps/${q(renderId)}/context`, { receipt_text: "", note_id: noteId }),
  clearMcpAppContext: (threadId: string, renderId: string, noteId: string) =>
    request<void>("DELETE", `/api/threads/${q(threadId)}/mcp-app-context?render_id=${q(renderId)}&note_id=${q(noteId)}`),
  queue: (threadId: string, signal?: AbortSignal) =>
    request<QueuedMessage[]>("GET", `/api/threads/${q(threadId)}/queue`, undefined, signal),
  enqueue: (threadId: string, prompt: string, attachmentIds: string[], admission?: Admission) =>
    request<QueuedMessage>("POST", `/api/threads/${q(threadId)}/queue`, {
      prompt,
      attachment_ids: attachmentIds,
      expected_harness: admission?.expectedHarness,
    }, undefined, admissionOptions(admission)),
  jjStatus: (threadId: string, signal?: AbortSignal) =>
    request<JjStatus | null>("GET", `/api/threads/${q(threadId)}/jj`, undefined, signal),
  threadSetup: (threadId: string, signal?: AbortSignal) =>
    request<ThreadSetup | null>("GET", `/api/threads/${q(threadId)}/setup`, undefined, signal),
  cancelSetup: (threadId: string) =>
    request<ThreadSetup | null>("POST", `/api/threads/${q(threadId)}/setup/cancel`, {}),
  preparationRetry: (threadId: string, signal?: AbortSignal) =>
    request<RetryPreparation | null>("GET", `/api/threads/${q(threadId)}/preparation`, undefined, signal),
  retryPreparation: (threadId: string, runId: string) =>
    request<Run>("POST", `/api/threads/${q(threadId)}/preparation/retry`, { run_id: runId } satisfies RetryPreparation),
  recoverSession: (threadId: string, runId: string, fresh: boolean) =>
    request<Run>("POST", `/api/threads/${q(threadId)}/runs/${q(runId)}/recover-session`, { fresh }),
  resumeQueue: (threadId: string) => request<void>("POST", `/api/threads/${q(threadId)}/queue/resume`),
  reorderQueue: (threadId: string, id: string, beforeId: string | null, expectedIds: string[]) =>
    request<QueuedMessage[]>("POST", `/api/threads/${q(threadId)}/queue/reorder`, {
      id,
      before_id: beforeId,
      expected_ids: expectedIds,
    }),
  editQueued: (id: string, prompt: string, expectedPrompt?: string) =>
    request<QueuedMessage>("PATCH", `/api/queue/${q(id)}`, {
      prompt,
      ...(expectedPrompt !== undefined ? { expected_prompt: expectedPrompt } : {}),
    } satisfies EditQueuedMessage),
  removeQueued: (id: string, expectedPrompt?: string) =>
    request<void>(
      "DELETE",
      expectedPrompt === undefined
        ? `/api/queue/${q(id)}`
        : `/api/queue/${q(id)}?expected_prompt_sha256=${sha256Hex(expectedPrompt)}`,
    ),
  sendQueuedNow: (id: string) => request<void>("POST", `/api/queue/${q(id)}/send-now`),
  steer: (threadId: string, prompt: string, messageId?: string) =>
    request<SteerResult>("POST", `/api/threads/${q(threadId)}/steer`, messageId ? { prompt, message_id: messageId } : { prompt }),
  restartSession: (threadId: string) => request<void>("POST", `/api/threads/${q(threadId)}/restart-session`),
  patchThread: (id: string, body: UpdateThread) =>
    request<Thread>("PATCH", `/api/threads/${q(id)}`, body),
  /** What the thread's engine has available. `refresh` asks the engine again. */
  threadTools: (threadId: string, refresh = false, signal?: AbortSignal) =>
    request<EngineTools>("GET", `/api/threads/${q(threadId)}/tools${refresh ? "?refresh=1" : ""}`, undefined, signal),
  threadLimits: (threadId: string, signal?: AbortSignal, force = false) =>
    request<EngineLimits>("GET", `/api/threads/${q(threadId)}/limits${force ? "?force=true" : ""}`, undefined, signal),
  /** `repoId` names one repository of a multi-repository thread (docs/multi-repo.md); left out, the primary repository's files. */
  searchFiles: (threadId: string, query: string, content: boolean, signal?: AbortSignal, repoId?: string) =>
    request<SearchHit[]>("GET", `/api/threads/${q(threadId)}/files/search?q=${q(query)}&content=${content}${repoId === undefined ? "" : `&repo_id=${q(repoId)}`}`, undefined, signal),
  /** `repoId` names one repository of a multi-repository thread (docs/multi-repo.md); left out, the primary repository's commits. */
  commits: (threadId: string, signal?: AbortSignal, repoId?: string) =>
    request<CommitInfo[]>("GET", `/api/threads/${q(threadId)}/commits${repoId === undefined ? "" : `?repo_id=${q(repoId)}`}`, undefined, signal),
  threadItem: (threadId: string, itemId: string, signal?: AbortSignal) =>
    request<unknown>("GET", `/api/threads/${q(threadId)}/items/${q(itemId)}`, undefined, signal),
  /** The engine consoles waiting for the person in one thread now (docs/cli-agent-attention.md). Local, read-only. */
  terminalAttention: (threadId: string, signal?: AbortSignal) =>
    request<TerminalAttentionOpen>(
      "GET",
      `/api/threads/${q(threadId)}/terminal-attention`,
      undefined,
      signal,
    ),
  /**
   * The person's answer to one waiting item, typed into that terminal for them (docs/cli-agent-attention.md). Person-class: it
   * carries the person key. Exactly one of `text` and `yes_no`; the service answers 204 and keeps neither.
   */
  answerTerminalAttention: (
    threadId: string,
    terminalId: string,
    answer: Pick<TerminalAttentionAnswer, "item_id"> &
      ({ text: string } | { yes_no: TerminalAnswerYesNo }),
  ) => request<void>("POST", `/api/threads/${q(threadId)}/terminals/${q(terminalId)}/answer`, answer),
  regenerateTitle: (id: string) => request<Thread>("POST", `/api/threads/${q(id)}/title`),
  reorderThreads: (ids: string[]) => request<void>("POST", "/api/threads/order", { ids }),
  /** Every archived thread, including those of a project that was removed. */
  archivedThreads: (signal?: AbortSignal) => request<Thread[]>("GET", "/api/threads?archived=true", undefined, signal),
  mentions: (threadId: string, query: string, signal?: AbortSignal) =>
    request<Mentions>("GET", `/api/threads/${q(threadId)}/mentions?q=${q(query)}`, undefined, signal),
  /** The engine's latest usage report for a thread, as the service kept it. */
  threadUsage: (threadId: string, signal?: AbortSignal) =>
    request<JsonValue | null>("GET", `/api/threads/${q(threadId)}/usage`, undefined, signal),
  commands: (threadId: string, signal?: AbortSignal) =>
    request<SlashCommand[]>("GET", `/api/threads/${q(threadId)}/commands`, undefined, signal, { share: true }),
  removeAttachment: (id: string) => request<void>("DELETE", `/api/attachments/${q(id)}`),
  uploadAttachment: async (threadId: string, file: File): Promise<Attachment> => {
    let response: Response;
    try {
      response = await fetch(serviceUrl(`/api/threads/${q(threadId)}/attachments?name=${q(file.name)}`), {
        method: "POST",
        credentials: "same-origin",
        headers: { ...authHeaders(), "Content-Type": file.type || "application/octet-stream" },
        body: file,
      });
    } catch {
      throw new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0);
    }
    if (!response.ok) throw await failureFrom(response);
    return (await response.json()) as Attachment;
  },

  /**
   * Where a kept attachment came from (docs/snapshots.md, "What the page sends to the service"). The route answers 404 for
   * another thread's attachment or one already sent, `source_too_large` over a limit, and `unsupported_type` for a file
   * that is not an image.
   */
  attachmentSource: (id: string, source: AttachmentSource) =>
    request<void>("PUT", `/api/attachments/${q(id)}/source`, source),

  projectThreadModes: (projectId: string, threadIds: readonly string[]) =>
    request<Record<string, CrewThreadMode | null>>("GET",
      `/api/projects/${q(projectId)}/thread-modes?ids=${threadIds.map(q).join(",")}`),
  threads: (projectId: string, signal?: AbortSignal) =>
    request<Thread[]>("GET", `/api/threads?project_id=${q(projectId)}`, undefined, signal, { share: true }),
  openInEditor: (threadId: string, body: { path: string; editor: string; line?: number; column?: number; repo_id?: string }) =>
    request<void>("POST", `/api/threads/${q(threadId)}/files/open`, body),
  /** `repoId` names one repository of a multi-repository thread; left out, the primary one (docs/multi-repo.md). */
  openPreviewFile: (threadId: string, path: string, repoId?: string) =>
    request<PreviewTab>("POST", `/api/threads/${q(threadId)}/previews/file`, { path, ...(repoId === undefined ? {} : { repo_id: repoId }) }),
  allThreads: (signal?: AbortSignal) =>
    request<Thread[]>("GET", "/api/threads", undefined, signal, { share: true }),
  adoptScratch: (threadId: string) => request<Project>("POST", `/api/threads/${q(threadId)}/adopt`, {}),
  thread: (id: string, signal?: AbortSignal) =>
    request<Thread>("GET", `/api/threads/${q(id)}`, undefined, signal),
  createThread: (body: CreateThread) => request<Thread>("POST", "/api/threads", body),
  deleteThread: (id: string) => request<void>("DELETE", `/api/threads/${q(id)}`),
  startRun: (
    threadId: string,
    prompt: string,
    attachmentIds: string[] = [],
    turn: Pick<StartRun, "model" | "effort" | "permission_mode" | "options" | "purpose"> = {},
    admission?: Admission,
  ) =>
    request<Run>("POST", `/api/threads/${q(threadId)}/runs`, {
      prompt,
      ...(attachmentIds.length > 0 ? { attachment_ids: attachmentIds } : {}),
      ...turn,
      expected_harness: admission?.expectedHarness,
    }, undefined, admissionOptions(admission)),
  searchMessages: (query: string, signal?: AbortSignal) =>
    request<MessageSearch>("GET", `/api/search/messages?q=${q(query)}&limit=20`, undefined, signal),
  cancelRun: (runId: string) => request<void>("POST", `/api/runs/${q(runId)}/cancel`),
  forceStop: (threadId: string) => request<unknown>("POST", `/api/threads/${q(threadId)}/force-stop`, {}),
  workflowScript: (threadId: string, callId: string, signal?: AbortSignal) =>
    request<WorkflowScript>("GET", `/api/threads/${q(threadId)}/workflows/${q(callId)}/script`, undefined, signal),
  stopWorkflow: (threadId: string, callId: string) =>
    request<WorkflowStop>("POST", `/api/threads/${q(threadId)}/workflows/${q(callId)}/stop`, {}),
  /** `scope` is the already-encoded query (`turn&run=...`). `repoId` names one repository of a multi-repository thread; left out, the primary one (docs/multi-repo.md). */
  diff: (threadId: string, signal?: AbortSignal, scope?: string, repoId?: string) => {
    const query = [scope ? `scope=${scope}` : "", repoId === undefined ? "" : `repo_id=${q(repoId)}`].filter(Boolean).join("&");
    return request<FileDiff[]>("GET", `/api/threads/${q(threadId)}/diff${query ? `?${query}` : ""}`, undefined, signal);
  },
  readOutsideFile: (threadId: string, path: string, signal?: AbortSignal) =>
    request<OutsideFile>("GET", `/api/threads/${q(threadId)}/files/outside?path=${q(path)}`, undefined, signal),
  resolveThreadPath: (threadId: string, body: ResolveThreadPath, signal?: AbortSignal) =>
    request<ResolvedThreadPath>("POST", `/api/threads/${q(threadId)}/paths/resolve`, body, signal),
  checkpoints: (threadId: string, signal?: AbortSignal) =>
    request<Checkpoint[]>("GET", `/api/threads/${q(threadId)}/checkpoints`, undefined, signal),
  /** One lightweight read of each turn's added/removed lines and changed files across the thread's trusted repositories. */
  turnTotals: (threadId: string, signal?: AbortSignal) =>
    request<ThreadTurnTotals[]>("GET", `/api/threads/${q(threadId)}/turn-totals`, undefined, signal),
  runChanges: (threadId: string, runId: string, signal?: AbortSignal) =>
    request<RunChanges>("GET", `/api/threads/${q(threadId)}/runs/${q(runId)}/changes`, undefined, signal),
  rewindThread: (threadId: string, runId: string, restoreFiles: boolean) =>
    request<RewindResult>("POST", `/api/threads/${q(threadId)}/rewind`, { run_id: runId, restore_files: restoreFiles }),
  forkThread: (threadId: string, runId: string) =>
    request<Thread>("POST", `/api/threads/${q(threadId)}/fork`, { run_id: runId }),
  forkBefore: (threadId: string, runId: string) =>
    request<Thread>("POST", `/api/threads/${q(threadId)}/fork`, { run_id: runId, before: true }),
  startSideChat: (threadId: string) => request<Thread>("POST", `/api/threads/${q(threadId)}/fork`, { side: true }),
  bringBack: (sideId: string) => request<void>("POST", `/api/threads/${q(sideId)}/bring-back`),

  recentApprovals: () => request<Approval[]>("GET", "/api/approvals"),
  pendingApprovals: (signal?: AbortSignal) =>
    request<Approval[]>("GET", "/api/approvals?state=pending", undefined, signal),
  decideApproval: (id: string, allow: boolean, remember: boolean, feedback?: string) =>
    request<Approval>("POST", `/api/approvals/${q(id)}/decide`, { allow, remember, ...(feedback ? { feedback } : {}) }),

  switchEngine: (threadId: string, engine: string, model: string | null) =>
    request<Thread>("POST", `/api/threads/${q(threadId)}/switch-engine`, { engine, model }),

  /** `body.repo_id` names one repository of a multi-repository thread; absent, the primary one. */
  gitAction: (threadId: string, body: GitAction) =>
    request<GitActionResult>("POST", `/api/threads/${q(threadId)}/git/action`, body),
  /** `repo_id` is a query parameter on this read and a body field on the two writes below; absent is the primary repository. */
  branches: (threadId: string, signal?: AbortSignal, repoId?: string) =>
    request<BranchInfo[]>("GET", `/api/threads/${q(threadId)}/branches${repoId === undefined ? "" : `?repo_id=${q(repoId)}`}`, undefined, signal),
  createBranch: (threadId: string, name: string, repoId?: string) =>
    request<void>("POST", `/api/threads/${q(threadId)}/branches`, { name, ...(repoId === undefined ? {} : { repo_id: repoId }) } satisfies CreateBranch),
  switchBranch: (threadId: string, name: string, repoId?: string) =>
    request<void>("POST", `/api/threads/${q(threadId)}/branches/switch`, { name, ...(repoId === undefined ? {} : { repo_id: repoId }) } satisfies SwitchBranch),
  restoreWorkspace: (threadId: string, runId: string, point: RestorePoint) =>
    request<void>("POST", `/api/threads/${q(threadId)}/restore`, { run_id: runId, point }),
};

export function readAssignments(threadId: string, signal?: AbortSignal) {
  return request<SessionPlanAssignment[]>("GET", `/api/threads/${q(threadId)}/session-plan/assignments`, undefined, signal);
}

export type ThreadBotsSummaryResult =
  | { status: "ok"; threads: Record<string, ThreadBotsResponse> }
  | { status: "not_found" }
  | { status: "unavailable" };

/** Fetches delegated bot summaries for up to 50 threads in one GET; `not_found` lets callers fall back. */
export async function readCrewThreadBotsSummarySafe(
  threadIds: readonly string[],
  signal?: AbortSignal,
): Promise<ThreadBotsSummaryResult> {
  const unique = [...new Set(threadIds.map((id) => id.trim()).filter(Boolean))].slice(0, 50);
  if (unique.length === 0) return { status: "ok", threads: {} };
  try {
    const query = unique.map(encodeURIComponent).join(",");
    const data = await request<{ threads: Record<string, ThreadBotsResponse> }>(
      "GET",
      `/api/crew/threads/bots-summary?ids=${query}`,
      undefined,
      signal,
      { share: true },
    );
    return { status: "ok", threads: data?.threads ?? {} };
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw error;
    return error instanceof ApiFailure && error.status === 404 ? { status: "not_found" } : { status: "unavailable" };
  }
}
