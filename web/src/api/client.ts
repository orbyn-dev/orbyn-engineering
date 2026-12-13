import type { AppUpdateRequest } from "../generated/AppUpdateRequest";
import { serviceUrl } from "./origin";
import { forgetPersonKey, personKeyHeaders } from "./personKey";
import { readToken } from "./token";
import { inBackground, inLane, laneFor } from "./lanes";
import { forgetSharedReads, sharedKey, sharedRead } from "./singleFlight";
import type { CreateBranch } from "../generated/CreateBranch";
import type { RewindResult } from "../generated/RewindResult";
import type { SwitchBranch } from "../generated/SwitchBranch";
import type { StartRun } from "../generated/StartRun";
import type { SteerResult } from "../generated/SteerResult";
import type { SkillPackStatus } from "../generated/SkillPackStatus";
import type { EngineUpdateOutcome } from "../generated/EngineUpdateOutcome";
import type { WorkflowScript } from "../generated/WorkflowScript";
import type { WorkflowStop } from "../generated/WorkflowStop";
import type { RenameSelectedProjects } from "../generated/RenameSelectedProjects";
import type { ChangeProjectIcon } from "../generated/ChangeProjectIcon";
import type { ChangeProjectImage } from "../generated/ChangeProjectImage";
import type { ChooseProjectImage } from "../generated/ChooseProjectImage";
import type { SearchProjectImages } from "../generated/SearchProjectImages";
import type { ProjectImageSearchResult } from "../generated/ProjectImageSearchResult";
import type { ProjectIconResource } from "../generated/ProjectIconResource";
import type { ResolveThreadPath } from "../generated/ResolveThreadPath";
import type { ResolvedThreadPath } from "../generated/ResolvedThreadPath";
import type { McpAppToolInfo } from "../generated/McpAppToolInfo";
import type { TerminalAttentionOpen } from "../generated/TerminalAttentionOpen";
import type {
  BranchInfo,
  GitAction,
  GitActionResult,
  CommitInfo,
  MessageSearch,
  RunChanges,
  SearchHit,
  EngineLimits,
  EngineTools,
  KeybindingsView,
  ApplyAllResult,
  Approval,
  AttachmentSource,
  AttachmentWithSource,
  Checkpoint,
  CloneJob,
  CreateThread,
  CustomEngine,
  EditorInfo,
  EngineFeedbackReceipt,
  EngineFeedbackRequest,
  EngineModels,
  EngineStatus,
  FileDiff,
  FsListing,
  OutsideFile,
  JsonValue,
  LibraryUpdateResult,
  LimitsOverview,
  Mentions,
  PreviewTab,
  Project,
  ProjectRemoval,
  QueuedMessage,
  Run,
  ServerInfo,
  PublishProject,
  RestorePoint,
  ServerSettings,
  ShellAction,
  ShellStatus,
  SlashCommand,
  Thread,
  UpdateStatus,
  UpdateThread,
  UsageReport,
  UsageScanProgress,
  WorkspaceSetup,
  WorkspaceStatus,
} from "./types";

/** A failed request. `code` is the server's stable code, or a local one below. */
export class ApiFailure extends Error {
  readonly code: string;
  readonly status: number;
  /** `already_decided` carries the existing `Approval` here. */
  readonly detail: unknown;

  constructor(code: string, message: string, status: number, detail?: unknown) {
    super(message);
    this.name = "ApiFailure";
    this.code = code;
    this.status = status;
    this.detail = detail;
  }
}

export const NETWORK_ERROR = "network_error";

/** Used by the shell to swap to sign-in when the session stops being accepted. */
let onUnauthorized: () => void = () => undefined;
export function setUnauthorizedHandler(handler: () => void): void {
  onUnauthorized = handler;
}

const SLOW_REQUEST_MS = 10_000;

let onSlowRequest: () => void = () => undefined;
export function setSlowRequestHandler(handler: () => void): void {
  onSlowRequest = handler;
}

export function authHeaders(): Record<string, string> {
  const token = readToken();
  return token ? { Authorization: `Bearer ${token}` } : {};
}

export async function failureFrom(response: Response): Promise<ApiFailure> {
  let code = `http_${response.status}`;
  let message = `The server answered ${response.status}.`;
  let detail: unknown;
  try {
    const body: unknown = await response.json();
    if (isRecord(body) && typeof body.code === "string") {
      code = body.code;
      if (typeof body.message === "string") message = body.message;
      detail = body.detail;
    }
  } catch {
    // Not an ApiError body; the status is all there is.
  }
  return new ApiFailure(code, message, response.status, detail);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

async function send<T>(
  method: string,
  path: string,
  body?: unknown,
  signal?: AbortSignal,
  extra?: Record<string, string>,
): Promise<T> {
  let response: Response;
  // Only a person route asks the shell for the key; every other request is unchanged.
  const person = await personKeyHeaders(method, path);
  try {
    response = await fetch(serviceUrl(path), {
      method,
      credentials: "same-origin",
      signal,
      headers: {
        ...authHeaders(),
        ...extra,
        ...person,
        ...(body === undefined ? {} : { "Content-Type": "application/json" }),
      },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw error;
    throw new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0);
  }
  if (!response.ok) {
    const failure = await failureFrom(response);
    if (response.status === 401) onUnauthorized();
    // A key the service refused is stale (it restarted); the next request asks the shell again.
    if (failure.code === "person_required") forgetPersonKey();
    throw failure;
  }
  if (response.status === 204) return undefined as T;
  const text = await response.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

/** `foreground`: the visible screen's own read, which never waits in the slow lane. */
export interface RequestOptions {
  priority?: "foreground";
  /** Extra headers, such as the nonce a confirmed account action sends back. */
  headers?: Record<string, string>;
  /**
   * Opt in: identical reads in flight share one request. Set only on reads a screen can start
   * from more than one place at the same moment; a write never joins one.
   */
  share?: boolean;
  /** Never join a read already in flight: the answer decides something, so it must be read now. */
  fresh?: boolean;
}

const unreachable = () => new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0);

/**
 * Slow reads queue in their own lane (see `lanes.ts`); everything else goes straight out.
 * A read that opts into sharing joins an identical one in flight (see `singleFlight.ts`), and
 * a write drops those flights so a read made after it never joins one sent before it.
 * The slow-request warning counts queued time.
 */
export function request<T>(
  method: string,
  path: string,
  body?: unknown,
  signal?: AbortSignal,
  options: RequestOptions = {},
): Promise<T> {
  const slow = setTimeout(() => onSlowRequest(), SLOW_REQUEST_MS);
  const lane = options.priority === "foreground" ? "interactive" : laneFor(method, path);
  const background = inBackground();
  const sendInLane = (own: AbortSignal | undefined) =>
    inLane(lane, own, (laned) => send<T>(method, path, body, laned, options.headers), unreachable, background);
  // A write may change what a read in flight answers. Clear when it is sent and again when it
  // settles, so a read awaited after it never joins one sent before or while it ran.
  const write = method !== "GET" && options.share !== true;
  let sent: Promise<T>;
  if (options.share === true && options.fresh !== true) {
    sent = sharedRead(sharedKey(method, path, body, options.headers), sendInLane, signal);
  } else {
    if (write) forgetSharedReads();
    sent = sendInLane(signal);
    if (write) sent = sent.finally(() => forgetSharedReads());
  }
  return sent.finally(() => clearTimeout(slow));
}

/** The bytes a sent message carried. JSON requests can't carry them, so this is separate. */
export async function attachmentBlob(id: string, signal?: AbortSignal): Promise<Blob> {
  let response: Response;
  try {
    response = await fetch(serviceUrl(`/api/attachments/${q(id)}/content`), {
      credentials: "same-origin",
      signal,
      headers: authHeaders(),
    });
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw error;
    throw new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0);
  }
  if (!response.ok) {
    const failure = await failureFrom(response);
    if (response.status === 401) onUnauthorized();
    throw failure;
  }
  return response.blob();
}

const q = encodeURIComponent;

export const api = {
  /** Whether GitHub and each provider's service answer from this machine. Asked for, never polled by the service. */
  dependencyHealth: (signal?: AbortSignal) =>
    request<import("../generated/DependencyHealth").DependencyHealth>("GET", "/api/health/dependencies", undefined, signal),
  /** Whether a program path runs, and its version. Runs `--version` with no shell, for at most five seconds. */
  probeBinary: (path: string) =>
    request<import("../generated/BinaryProbe").BinaryProbe>("POST", "/api/engines/probe-binary", { path } satisfies import("../generated/ProbeBinary").ProbeBinary),
  /** How many conversations an engine keeps in its own history folder. */
  nativeSessionCount: (engineId: string, signal?: AbortSignal) =>
    request<import("./types").NativeSessionCount>("GET", `/api/engines/${q(engineId)}/native-sessions/count`, undefined, signal),
  /** What Delete now, or Delete settled worktrees, would remove: counts and sizes. Changes nothing. `kinds` limits it to those entry kinds. */
  storageCleanupPreview: (signal?: AbortSignal, kinds?: string[]) =>
    request<import("./types").CleanupPreview>("GET", `/api/storage/cleanup/preview${kinds ? `?kinds=${kinds.map(encodeURIComponent).join(",")}` : ""}`, undefined, signal),
  /** A task's last 50 firings, newest first. */
  taskRuns: (taskId: string, signal?: AbortSignal) =>
    request<import("../generated/TaskRun").TaskRun[]>("GET", `/api/tasks/${q(taskId)}/runs`, undefined, signal),
  /** Whether the webhook takes requests and its address up to the token, which is never returned. */
  taskWebhook: (taskId: string, signal?: AbortSignal) =>
    request<import("../generated/WebhookAddress").WebhookAddress>("GET", `/api/tasks/${q(taskId)}/webhook`, undefined, signal),
  /** Every scheduled task, with when it last ran. */
  tasks: (signal?: AbortSignal) => request<import("./types").ScheduledTask[]>("GET", "/api/tasks", undefined, signal),
  /** Starts a task's run now, outside its schedule. */
  runTask: (taskId: string) => request<void>("POST", `/api/tasks/${q(taskId)}/run`),
  /** What a task's webhook received, newest first, each with the sender the headers name when they name one. */
  taskDeliveries: (taskId: string, signal?: AbortSignal) =>
    request<import("../generated/WebhookDelivery").WebhookDelivery[]>("GET", `/api/tasks/${q(taskId)}/deliveries`, undefined, signal),
  /** Issues a new webhook address. The old one stops working, and the new one is returned only here. */
  rotateTaskWebhook: (taskId: string) =>
    request<import("../generated/WebhookEndpoint").WebhookEndpoint>("POST", `/api/tasks/${q(taskId)}/webhook`),
  repositoryStar: (signal?: AbortSignal) => request<import("../generated/RepositoryStarStatus").RepositoryStarStatus>("GET", "/api/source-control/repository-star", undefined, signal),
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
  mcpAppContext: (threadId: string, renderId: string, text: string) =>
    request<void>("PUT", `/api/threads/${q(threadId)}/mcp-apps/${q(renderId)}/context`, { text }),
  clearMcpAppContext: (threadId: string) => request<void>("DELETE", `/api/threads/${q(threadId)}/mcp-app-context`),
  queue: (threadId: string, signal?: AbortSignal) =>
    request<QueuedMessage[]>("GET", `/api/threads/${q(threadId)}/queue`, undefined, signal),
  enqueue: (threadId: string, prompt: string, attachmentIds: string[]) =>
    request<QueuedMessage>("POST", `/api/threads/${q(threadId)}/queue`, {
      prompt,
      attachment_ids: attachmentIds,
    }),
  jjStatus: (threadId: string, signal?: AbortSignal) =>
    request<import("../generated/JjStatus").JjStatus | null>("GET", `/api/threads/${q(threadId)}/jj`, undefined, signal),
  threadSetup: (threadId: string, signal?: AbortSignal) =>
    request<import("../generated/ThreadSetup").ThreadSetup | null>("GET", `/api/threads/${q(threadId)}/setup`, undefined, signal),
  cancelSetup: (threadId: string) =>
    request<import("../generated/ThreadSetup").ThreadSetup | null>("POST", `/api/threads/${q(threadId)}/setup/cancel`, {}),
  preparationRetry: (threadId: string, signal?: AbortSignal) => request<import("../generated/RetryPreparation").RetryPreparation | null>("GET", `/api/threads/${q(threadId)}/preparation`, undefined, signal),
  retryPreparation: (threadId: string, runId: string) => request<Run>("POST", `/api/threads/${q(threadId)}/preparation/retry`, { run_id: runId } satisfies import("../generated/RetryPreparation").RetryPreparation),
  recoverSession: (threadId: string, runId: string, fresh: boolean) =>
    request<Run>("POST", `/api/threads/${q(threadId)}/runs/${q(runId)}/recover-session`, { fresh }),
  resumeQueue: (threadId: string) => request<void>("POST", `/api/threads/${q(threadId)}/queue/resume`),
  removeQueued: (id: string) => request<void>("DELETE", `/api/queue/${q(id)}`),
  sendQueuedNow: (id: string) => request<void>("POST", `/api/queue/${q(id)}/send-now`),
  steer: (threadId: string, prompt: string, messageId?: string) =>
    request<SteerResult>("POST", `/api/threads/${q(threadId)}/steer`, messageId ? { prompt, message_id: messageId } : { prompt }),
  restartSession: (threadId: string) => request<void>("POST", `/api/threads/${q(threadId)}/restart-session`),
  patchThread: (id: string, body: UpdateThread) =>
    request<Thread>("PATCH", `/api/threads/${q(id)}`, body),
  /** What the thread's engine has available. `refresh` asks the engine again. */
  threadTools: (threadId: string, refresh = false, signal?: AbortSignal) =>
    request<EngineTools>("GET", `/api/threads/${q(threadId)}/tools${refresh ? "?refresh=1" : ""}`, undefined, signal),
  /** The same for Settings: an engine, without a thread. */
  engineTools: (engine: string, refresh = false, signal?: AbortSignal) =>
    request<EngineTools>("GET", `/api/engines/${q(engine)}/tools${refresh ? "?refresh=1" : ""}`, undefined, signal),
  threadLimits: (threadId: string, signal?: AbortSignal, force = false) =>
    request<EngineLimits>("GET", `/api/threads/${q(threadId)}/limits${force ? "?force=true" : ""}`, undefined, signal),
  /** `repoId` names one repository of a multi-repository thread (docs/multi-repo.md); left out, the primary repository's files. */
  searchFiles: (threadId: string, query: string, content: boolean, signal?: AbortSignal, repoId?: string) =>
    request<SearchHit[]>("GET", `/api/threads/${q(threadId)}/files/search?q=${q(query)}&content=${content}${repoId === undefined ? "" : `&repo_id=${q(repoId)}`}`, undefined, signal),
  /** `repoId` names one repository of a multi-repository thread (docs/multi-repo.md); left out, the primary repository's commits. */
  commits: (threadId: string, signal?: AbortSignal, repoId?: string) =>
    request<CommitInfo[]>("GET", `/api/threads/${q(threadId)}/commits${repoId === undefined ? "" : `?repo_id=${q(repoId)}`}`, undefined, signal),
  keybindings: (signal?: AbortSignal) =>
    request<KeybindingsView>("GET", "/api/keybindings", undefined, signal, { share: true }),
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
    answer: Pick<import("../generated/TerminalAttentionAnswer").TerminalAttentionAnswer, "item_id"> &
      ({ text: string } | { yes_no: import("../generated/TerminalAnswerYesNo").TerminalAnswerYesNo }),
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
  uploadAttachment: async (threadId: string, file: File): Promise<AttachmentWithSource> => {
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
    return (await response.json()) as AttachmentWithSource;
  },

  /**
   * Where a kept attachment came from (docs/snapshots.md, "What the page sends to the service"). The route answers 404 for
   * another thread's attachment or one already sent, `source_too_large` over a limit, and `unsupported_type` for a file
   * that is not an image.
   */
  attachmentSource: (id: string, source: AttachmentSource) =>
    request<void>("PUT", `/api/attachments/${q(id)}/source`, source),

  usage: (days: number, signal?: AbortSignal, device?: string) =>
    request<UsageReport>("GET", `/api/usage?days=${days}${device && device !== "all" ? `&device=${q(device)}` : ""}`, undefined, signal),
  refreshUsage: (days: number, device?: string) =>
    request<UsageReport>("POST", `/api/usage/refresh?days=${days}${device && device !== "all" ? `&device=${q(device)}` : ""}`),
  /** Files done against files total per engine while a usage scan runs (a refresh during a scan joins it). */
  usageScan: (signal?: AbortSignal) => request<UsageScanProgress>("GET", "/api/usage/scan", undefined, signal),
  engineLimits: (engine: string, force: boolean, signal?: AbortSignal) =>
    request<EngineLimits>("GET", `/api/engines/${q(engine)}/limits${force ? "?force=true" : ""}`, undefined, signal),
  limits: (force: boolean, signal?: AbortSignal) =>
    request<LimitsOverview>("GET", `/api/limits${force ? "?force=true" : ""}`, undefined, signal),
  /** `refresh` reads now, whatever the service has kept, for a check the person asked for. */
  updates: (signal?: AbortSignal, refresh = false) => request<UpdateStatus>("GET", `/api/updates${refresh ? "?refresh=1" : ""}`, undefined, signal),
  shell: (signal?: AbortSignal, fresh = false) =>
    request<ShellStatus>("GET", "/api/shell", undefined, signal, { share: true, fresh }),
  shellAction: (action: ShellAction) => request<void>("POST", "/api/shell/actions", { action }),
  checkUpdates: () => request<UpdateStatus>("POST", "/api/updates/check"),
  applyAppUpdate: (update: AppUpdateRequest) => request<void>("POST", "/api/updates/app/apply", update),
  downloadAppUpdate: (update: AppUpdateRequest) => request<void>("POST", "/api/updates/app/download", update),
  applyAllUpdates: () => request<ApplyAllResult>("POST", "/api/updates/apply-all"),
  settings: (signal?: AbortSignal) =>
    request<ServerSettings>("GET", "/api/settings", undefined, signal),
  putSettings: (body: ServerSettings) => request<ServerSettings>("PUT", "/api/settings", body),
  /** Changes some settings on top of what the service holds now. PUT replaces everything,
   * so building the body from a screen's older copy could undo someone else's change. */
  updateSettings: async (change: (current: ServerSettings) => ServerSettings) =>
    api.putSettings(change(await api.settings())),

  workspace: (signal?: AbortSignal, refresh = false) =>
    request<WorkspaceStatus>("GET", `/api/workspace${refresh ? "?refresh=1" : ""}`, undefined, signal),
  setupWorkspace: (body: WorkspaceSetup) =>
    request<WorkspaceStatus>("POST", "/api/workspace/setup", body),
  updateLibrary: (apply: boolean) =>
    request<LibraryUpdateResult>("POST", "/api/workspace/update", { apply }),
  rollbackLibrary: () => request<LibraryUpdateResult>("POST", "/api/workspace/rollback"),
  createProject: (name: string, path?: string) =>
    request<Project>("POST", "/api/projects/create", { name, readme: true, ...(path ? { path } : {}) }),
  addProject: (path: string) => request<Project>("POST", "/api/projects/add", { path }),
  renameSelectedProjects: (change: RenameSelectedProjects) => request<Project[]>("POST", "/api/settings/projects/rename", change),
  changeProjectIcon: (change: ChangeProjectIcon) => request<Project[]>("POST", "/api/settings/projects/icon", change),
  changeProjectImage: (change: ChangeProjectImage) => request<Project[]>("POST", "/api/settings/projects/image", change),
  /** Opens the desktop app's image dialog; `undefined` means the person cancelled. */
  chooseProjectImage: (change: ChooseProjectImage) =>
    request<Project[] | undefined>("POST", "/api/settings/projects/image/choose", change),
  searchProjectImages: (query: SearchProjectImages, signal?: AbortSignal) => request<ProjectImageSearchResult>("POST", "/api/settings/projects/image-search", query, signal),
  projectIconResource: (id: string, signal?: AbortSignal) => request<ProjectIconResource>("GET", `/api/projects/${encodeURIComponent(id)}/icon/resource`, undefined, signal),
  clones: (signal?: AbortSignal) => request<CloneJob[]>("GET", "/api/clones", undefined, signal),
  startClone: (url: string) => request<CloneJob>("POST", "/api/clones", { url }),
  cancelClone: (id: string) => request<void>("POST", `/api/clones/${q(id)}/cancel`),
  retryClone: (id: string) => request<CloneJob>("POST", `/api/clones/${q(id)}/retry`),
  removeProject: (id: string, confirm: boolean) =>
    request<ProjectRemoval>("DELETE", `/api/projects/${q(id)}${confirm ? "?confirm=true" : ""}`),

  skills: (signal?: AbortSignal) => request<SkillPackStatus>("GET", "/api/skills", undefined, signal),
  info: (signal?: AbortSignal) =>
    request<ServerInfo>("GET", "/api/info", undefined, signal, { share: true }),
  signIn: (key: string) => request<void>("POST", "/auth/session", { key }),

  projects: (signal?: AbortSignal) => request<Project[]>("GET", "/api/projects", undefined, signal),
  trustProject: (id: string) => request<Project>("POST", `/api/projects/${q(id)}/trust`),
  /** Starts Git in an added project's folder; the service refuses one that is untrusted, already a repository or gone. */
  initProjectGit: (id: string) => request<Project>("POST", `/api/projects/${q(id)}/git/init`),
  browse: (path: string | null, signal?: AbortSignal) =>
    request<FsListing>("GET", `/api/fs/browse${path ? `?path=${q(path)}` : ""}`, undefined, signal),

  threads: (projectId: string, signal?: AbortSignal) =>
    request<Thread[]>("GET", `/api/threads?project_id=${q(projectId)}`, undefined, signal, { share: true }),
  editors: (signal?: AbortSignal) => request<EditorInfo[]>("GET", "/api/editors", undefined, signal, { share: true }),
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
  ) =>
    request<Run>("POST", `/api/threads/${q(threadId)}/runs`, {
      prompt,
      ...(attachmentIds.length > 0 ? { attachment_ids: attachmentIds } : {}),
      ...turn,
    }),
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

  pendingApprovals: (signal?: AbortSignal) =>
    request<Approval[]>("GET", "/api/approvals?state=pending", undefined, signal),
  decideApproval: (id: string, allow: boolean, remember: boolean, feedback?: string) =>
    request<Approval>("POST", `/api/approvals/${q(id)}/decide`, { allow, remember, ...(feedback ? { feedback } : {}) }),

  engines: (signal?: AbortSignal) =>
    request<EngineStatus[]>("GET", "/api/engines", undefined, signal),
  models: (engine: string, signal?: AbortSignal, refresh = false) =>
    request<EngineModels>("GET", `/api/engines/${q(engine)}/models${refresh ? "?refresh=true" : ""}`, undefined, signal),
  sendFeedback: (engine: string, body: EngineFeedbackRequest) =>
    request<EngineFeedbackReceipt>("POST", `/api/engines/${q(engine)}/feedback`, body),
  switchEngine: (threadId: string, engine: string, model: string | null) =>
    request<Thread>("POST", `/api/threads/${q(threadId)}/switch-engine`, { engine, model }),
  refreshEngines: () => request<EngineStatus[]>("POST", "/api/engines/refresh"),
  updateEngine: (id: string) => request<void>("POST", `/api/engines/${q(id)}/update`),
  updateAllEngines: () => request<EngineUpdateOutcome[]>("POST", "/api/engines/update-all"),
  installEngine: (id: string) => request<EngineStatus>("POST", `/api/engines/${q(id)}/install`),
  installRecommended: (id: string) => request<void>("POST", `/api/engines/${q(id)}/install-recommended`),
  addCustomEngine: (body: CustomEngine) =>
    request<EngineStatus>("POST", "/api/engines/custom", body),
  removeCustomEngine: (id: string) => request<void>("DELETE", `/api/engines/custom/${q(id)}`),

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
  publishProject: (projectId: string, body: PublishProject) =>
    request<void>("POST", `/api/projects/${q(projectId)}/publish`, body),
  restoreWorkspace: (threadId: string, runId: string, point: RestorePoint) =>
    request<void>("POST", `/api/threads/${q(threadId)}/restore`, { run_id: runId, point }),

  gateHistory: (signal?: AbortSignal) =>
    request<import("../generated/GateHistorySummary").GateHistorySummary>("GET", "/api/gate/history", undefined, signal),



};

export type { JsonValue };
