import { request } from "../../api/client";
import type { IdeOpenFileRequest, IdeSelectionHandoff, IdeStatus, SetIdeMode } from "../../api/types";

import { serviceSocketUrl } from "../../api/origin";
import { readToken } from "../../api/token";
import type { ExplorerFileAction } from "../../generated/ExplorerFileAction";
import type { ExplorerTree } from "../../generated/ExplorerTree";
import type { ExplorerWorktrees } from "../../generated/ExplorerWorktrees";
import type { FileContent } from "../../api/types";
import type { FileDiff } from "../../generated/FileDiff";
import type { OpenCheckoutFileOutside } from "../../generated/OpenCheckoutFileOutside";
import type { OpenTerminal } from "../../generated/OpenTerminal";
import type { RenameTerminal } from "../../generated/RenameTerminal";
import type { CheckoutSearchResults } from "../../generated/CheckoutSearchResults";
import type { SetCheckoutStage } from "../../generated/SetCheckoutStage";
import type { TerminalInfo } from "../../generated/TerminalInfo";
import type { TerminalScrollback } from "../../generated/TerminalScrollback";
import type { WriteFile } from "../../generated/WriteFile";

/** ADE ↔ IDE mode status, mode switching, file open and selection handoff API. */
export const ideApi = {
  status: (signal?: AbortSignal) => request<IdeStatus>("GET", "/api/ide/status", undefined, signal),
  setMode: (req: SetIdeMode) => request<IdeStatus>("POST", "/api/ide/mode", req),
  openFile: (req: IdeOpenFileRequest) => request<IdeStatus>("POST", "/api/ide/open", req),
  handoff: (req: IdeSelectionHandoff) => request<void>("POST", "/api/ide/handoff", req),
};

export { forgetPersonKey, personKeyProtocols } from "../../api/personKey";

export interface CodeRoot {
  projectId: string;
  repoId?: string;
  worktreeId: string;
  /** Absolute checkout captured alongside its opaque revision for local file annotations. */
  worktreePath?: string;
  revision: string;
}

const encode = encodeURIComponent;
const rootsPath = (id: string) => `/projects/${encode(id)}/worktrees`;

export function codeRoots(projectId: string, repoId?: string, signal?: AbortSignal, refresh = false) {
  const query = new URLSearchParams();
  if (refresh) query.set("refresh", "1");
  if (repoId) query.set("repo_id", repoId);
  const qs = query.toString();
  return request<ExplorerWorktrees>("GET", `/api${rootsPath(projectId)}${qs ? `?${qs}` : ""}`, undefined, signal);
}

/** Capture the checkout once. An outstanding save or terminal must never follow a project switch. */
export function checkoutApi({ projectId, repoId, worktreeId, revision }: CodeRoot) {
  if (!projectId || !worktreeId || !revision) throw new Error("Reopen this checkout to continue.");
  const base = `${rootsPath(projectId)}/${encode(worktreeId)}`;
  const path = (suffix: string, params: Record<string, string> = {}, prefix = "/api") => {
    const query = new URLSearchParams({ ...params, checkout_revision: revision });
    if (repoId) query.set("repo_id", repoId);
    return `${prefix}${base}/${suffix}?${query}`;
  };
  const terminal = (id: string) => `terminals/${encode(id)}`;
  return {
    tree: (folder: string, signal?: AbortSignal, filter = "", refresh = false) =>
      request<ExplorerTree>(
        "GET",
        path("tree", refresh ? { path: folder, filter, refresh: "1" } : { path: folder, filter }),
        undefined,
        signal,
      ),
    fileAction: (action: ExplorerFileAction) => request<void>("POST", path("file-actions"), action),
    openOutside: (body: OpenCheckoutFileOutside) => request<void>("POST", path("files/open-outside"), body),
    read: (file: string, signal?: AbortSignal, full = false) =>
      request<FileContent>("GET", path("files/content", { path: file, full: String(full) }), undefined, signal),
    save: (body: Omit<WriteFile, "repo_id">) => request<FileContent>("PUT", path("files/content"), body),
    search: (q: string, content: boolean, signal?: AbortSignal) =>
      request<CheckoutSearchResults>("GET", path("files/search", { q, content: String(content) }), undefined, signal),
    diff: (scope: "worktree" | "staged", signal?: AbortSignal) =>
      request<FileDiff[]>("GET", path("diff", { scope }), undefined, signal),
    stage: (body: SetCheckoutStage) => request<void>("POST", path("stage"), body),
    terminals: (signal?: AbortSignal) => request<TerminalInfo[]>("GET", path("terminals"), undefined, signal),
    openTerminal: (body: OpenTerminal) => request<TerminalInfo>("POST", path("terminals"), body),
    renameTerminal: (id: string, body: RenameTerminal) => request<TerminalInfo>("PATCH", path(terminal(id)), body),
    closeTerminal: (id: string) => request<void>("DELETE", path(terminal(id))),
    scrollback: (id: string, signal?: AbortSignal) =>
      request<TerminalScrollback>("GET", path(`${terminal(id)}/scrollback`), undefined, signal),
    socketUrl: (id: string, observe = false) => {
      const token = readToken();
      const params: Record<string, string> = {};
      if (token) params.token = token;
      if (observe) params.observe = "true";
      return serviceSocketUrl(path(terminal(id), params, "/ws"), window.location);
    },
  };
}

export type CheckoutApi = ReturnType<typeof checkoutApi>;
