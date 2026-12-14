import { request } from "../../api/client";
import type { IdeOpenFileRequest, IdeSelectionHandoff, IdeStatus, SetIdeMode } from "../../api/types";

/** ADE ↔ IDE mode status, mode switching, file open and selection handoff API. */
export const ideApi = {
  status: (signal?: AbortSignal) => request<IdeStatus>("GET", "/api/ide/status", undefined, signal),
  setMode: (req: SetIdeMode) => request<IdeStatus>("POST", "/api/ide/mode", req),
  openFile: (req: IdeOpenFileRequest) => request<IdeStatus>("POST", "/api/ide/open", req),
  handoff: (req: IdeSelectionHandoff) => request<void>("POST", "/api/ide/handoff", req),
};
