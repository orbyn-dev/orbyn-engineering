import type { DiffSource } from "./ChangesHeader";

/** The panel owns one reading position. Keep no patch content or background readers alive behind other tabs. */
export interface DiffBookmark {
  threadId: string;
  repoId?: string;
  source: DiffSource;
  pickedRun: string | null;
  picked: string | null;
  pickedBase: string | null;
  path: string | null;
  filter: string;
  allFiles: boolean;
  collapsed: boolean;
  scope: string | null;
  top: number;
  listTop: number;
  full: boolean;
}
