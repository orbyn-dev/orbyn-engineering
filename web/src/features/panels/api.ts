// The one door this feature uses to reach the API client. Named operations and
// hooks live here; no file in the feature calls the transport directly.
import { request, request as clientRequest } from "../../api/client";
import type {
  BrowserProfile,
  ForgeStatus,
  FileContent,
  LocalServer,
  PickedElement,
  PreviewTab,
  ProjectFileView,
  TerminalInfo,
} from "../../api/types";
import type { PreviewCopy } from "../../generated/PreviewCopy";
import type { ThreadRestorePreview } from "../../generated/ThreadRestorePreview";

const q = encodeURIComponent;
const thread = (threadId: string) => `/api/threads/${q(threadId)}`;
const previews = (threadId: string) => `${thread(threadId)}/previews`;
const preview = (threadId: string, tabId: string) => `${previews(threadId)}/${q(tabId)}`;

export type PreviewSize = { width: number; height: number };
export type PreviewView = { zoom?: number; appearance?: string; mobile?: boolean };
export type PreviewInput = { kind: string; x?: number; y?: number; delta_y?: number; text?: string };

export function listPreviewTabs(threadId: string, signal?: AbortSignal, fresh = false) {
  return request<PreviewTab[]>("GET", previews(threadId), undefined, signal, { share: true, fresh });
}

export function openPreview(threadId: string, body: { url: string; width: number; height: number; private?: boolean; profile?: string }) {
  return request<PreviewTab>("POST", previews(threadId), body);
}

export function navigatePreview(threadId: string, tabId: string, url: string) {
  return request("POST", `${preview(threadId, tabId)}/navigate`, { url });
}

export function changePreviewView(threadId: string, tabId: string, change: PreviewView) {
  return request("POST", `${preview(threadId, tabId)}/view`, change);
}

export function reloadPreview(threadId: string, tabId: string, hard: boolean) {
  return request("POST", `${preview(threadId, tabId)}/reload`, { hard });
}

export function stopPreview(threadId: string, tabId: string) {
  return request("POST", `${preview(threadId, tabId)}/stop`, {});
}

export function clearPreview(threadId: string, tabId: string, what: { cookies?: boolean; cache?: boolean }) {
  return request("POST", `${preview(threadId, tabId)}/clear`, what);
}

export function resizePreview(threadId: string, tabId: string, size: PreviewSize) {
  return request("POST", `${preview(threadId, tabId)}/resize`, size);
}

export function popOutPreview(threadId: string, tabId: string) {
  return request("POST", `${preview(threadId, tabId)}/window`);
}

export function stepPreviewHistory(threadId: string, tabId: string, back: boolean) {
  return request("POST", `${preview(threadId, tabId)}/history`, { back });
}

export function closePreview(threadId: string, tabId: string) {
  return request("DELETE", preview(threadId, tabId));
}

export function clearPreviewConsole(threadId: string, tabId: string) {
  return request("DELETE", `${preview(threadId, tabId)}/console`);
}

export function setPreviewControl(threadId: string, tabId: string, human: boolean) {
  return request<PreviewTab>("POST", `${preview(threadId, tabId)}/control`, { human });
}

export function sendPreviewInput(threadId: string, tabId: string, body: PreviewInput) {
  return request("POST", `${preview(threadId, tabId)}/input`, body);
}

export function pickPreviewElement(threadId: string, tabId: string, point: { x: number; y: number }) {
  return request<PickedElement>("POST", `${preview(threadId, tabId)}/pick`, point);
}

export function copyPreview(threadId: string, tabId: string) {
  return request<PreviewCopy>("POST", `${preview(threadId, tabId)}/copy`);
}

export function previewRecordingEndpoint(threadId: string, tabId: string) {
  return `${preview(threadId, tabId)}/recording`;
}

/** The transport a recording picks between writes and reads with. */
export const previewTransport = clientRequest;

export function choosePreviewFiles(threadId: string, tabId: string, files: string[]) {
  return request("POST", `${preview(threadId, tabId)}/chooser`, { files });
}

export function listBrowserProfiles(signal?: AbortSignal) {
  return request<BrowserProfile[]>("GET", "/api/browser-profiles", undefined, signal);
}

export function listThreadServers(threadId: string, signal?: AbortSignal) {
  return request<LocalServer[]>("GET", `${thread(threadId)}/servers`, undefined, signal);
}

export function stopThreadServer(threadId: string, pid: number) {
  return request<void>("POST", `${thread(threadId)}/servers/${pid}/stop`);
}

export function stopBackgroundTask(threadId: string, taskId: string) {
  return request<void>("POST", `${thread(threadId)}/background-tasks/${q(taskId)}/stop`);
}

/** `repoId` names the repository of a multi-repository thread whose worktree holds the repo-relative `path`; left out, it is the primary repository (docs/multi-repo.md, "Per-repository Git routes"). `full` opens a file past the plain read's cap (`max_bytes`), up to the service's hard limit (`413 file_too_large` above it). */
export function readThreadFile(threadId: string, path: string, signal?: AbortSignal, repoId?: string, full = false) {
  return request<FileContent>("GET", `${thread(threadId)}/files/content?path=${q(path)}${repoId === undefined ? "" : `&repo_id=${q(repoId)}`}${full ? "&full=true" : ""}`, undefined, signal);
}

/** `repo_id` is in the body beside the repo-relative `path`, only for a file of a repository that is not the primary. */
export function saveThreadFile(threadId: string, body: { path: string; content: string; base_revision: string | null; repo_id?: string }) {
  return request<FileContent>("PUT", `${thread(threadId)}/files/content`, body);
}

/** Unstages one hunk (single-file unified patch) from the repository index without touching the working tree. */
export function unstageThreadHunk(threadId: string, body: { path: string; patch: string; repo_id?: string }) {
  return request<void>("POST", `${thread(threadId)}/diff/unstage`, body);
}

/** `repoId` resolves `path` in that repository's worktree, including the primary repository. Without it, browser preview resolves `path` in the thread's task folder (docs/multi-repo.md). */
export function openThreadFileInBrowser(threadId: string, path: string, repoId?: string) {
  return request("POST", `${thread(threadId)}/previews/file`, { path, ...(repoId === undefined ? {} : { repo_id: repoId }) });
}

export function listTerminals(threadId: string, signal?: AbortSignal) {
  return request<TerminalInfo[]>("GET", `${thread(threadId)}/terminals`, undefined, signal);
}

export function startTerminal(threadId: string, body: unknown) {
  return request<TerminalInfo>("POST", `${thread(threadId)}/terminals?browser=true`, body);
}

export function startConsole(threadId: string) {
  return request<TerminalInfo>("POST", `${thread(threadId)}/console`, {});
}

export function closeTerminal(threadId: string, terminalId: string) {
  return request("DELETE", `${thread(threadId)}/terminals/${q(terminalId)}`);
}

export function listThreadScripts(threadId: string, signal?: AbortSignal) {
  return request<ProjectFileView>("GET", `${thread(threadId)}/scripts`, undefined, signal);
}

/** Read-only preview of recreating the thread's missing managed Git worktree at its recorded branch tip. */
export function previewThreadWorktreeRestore(threadId: string, signal?: AbortSignal) {
  return request<ThreadRestorePreview>("GET", `${thread(threadId)}/worktree/restore`, undefined, signal);
}

/** Recreates the thread's missing managed Git worktree after explicit user confirmation of the preview. */
export function restoreThreadWorktree(threadId: string, preview: ThreadRestorePreview) {
  return request<ThreadRestorePreview>("POST", `${thread(threadId)}/worktree/restore`, preview);
}

export { ApiFailure, api, authHeaders } from "../../api/client";
export { serviceSocketUrl, serviceUrl } from "../../api/origin";
export { pullsApi } from "../../api/pulls";
export { canSendPersonKey, forgetPersonKey, personKeyProtocols } from "../../api/personKey";
export type { ThreadRestorePreview };
export { inDesktopApp } from "../../api/shell";
export { readToken } from "../../api/token";
export { semDiff, semImpact } from "../../api/sem";
export type { SemDiffParams, SemImpactParams } from "../../api/sem";

export function publicationHosts(signal: AbortSignal) {
  return request<ForgeStatus[]>("GET", "/api/forges?rescan=true", undefined, signal);
}

export { readChatHint } from "../../api/endpoints/chatHints";
