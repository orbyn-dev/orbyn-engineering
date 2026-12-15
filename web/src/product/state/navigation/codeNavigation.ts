import type { IdeOpenFileRequest } from "../../../api/types";

export type OpenCodeLocation = IdeOpenFileRequest & {
  worktreeId?: string;
  repoId?: string;
  worktreePath?: string;
};

type OpenLocation = (target: OpenCodeLocation) => Promise<void>;
let openLocation: OpenLocation | undefined;

/** Registered by the workspace host. Reviews can request a file without loading the editor. */
export function registerCodeNavigation(open: OpenLocation) {
  openLocation = open;
}

export async function openCodeLocation(target: OpenCodeLocation) {
  if (!openLocation) throw new Error("The Code workspace is unavailable.");
  await openLocation(target);
}
