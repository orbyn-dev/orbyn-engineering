import { useMemo } from "react";
import { slugify } from "../../../lib/format";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { worktreePurpose, type DraftSnapShot } from "../../../product/state/draftStore";
import type { Thread } from "../../../api/types";
import { isSnapShotSource, sourceBodyToSend, useSnapshot } from "../../snapshot";
import { api } from "../api";

export type OpenMenu = { kind: "checkout"; x: number; y: number };

export interface ModelChoice {
  engine: string;
  model: string | null;
}

export const MAX_PREVIOUS_WORKTREES = 5;

export const useThreadList = () => {
  const threads = useWorkspace((state) => state.threads);
  return useMemo(() => Object.values(threads), [threads]);
};

/** The checkout purposes the composer offers, newest first. */
export const recentWorktreePurposes = (threads: Thread[], projectId: string | null) =>
  [...new Set(
    threads
      .filter((thread) => thread.project_id === projectId && thread.worktree)
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at))
      .map((thread) => worktreePurpose(thread.worktree?.path ?? "")),
  )].slice(0, MAX_PREVIOUS_WORKTREES);

/** A worktree purpose nothing else has, so each background send gets its own checkout. */
export const uniquePurpose = (base: string) => [slugify(base) || "thread", crypto.randomUUID().slice(0, 6)].join("-");

/**
 * The seed a draft hands the service for the new worktree's branch name: the typed goal
 * with its whitespace normalized, cut to 50 characters plus `...` when longer, so 53
 * characters at most. It names the branch only and never becomes the thread title, which
 * stays "New thread" so the first message still generates it.
 */
export const branchNameSeed = (text: string): string => {
  const normalized = text.trim().replace(/\s+/gu, " ");
  const characters = Array.from(normalized);
  return characters.length <= 50 ? normalized : `${characters.slice(0, 50).join("")}...`;
};

/** Uploads draft files and Snap Shots onto a thread, discarding failed Snap Shot captures. */
export async function uploadDraftAttachments(
  threadId: string,
  files: readonly File[],
  snapShots: readonly DraftSnapShot[],
): Promise<string[]> {
  const attached = await Promise.all(files.map((file) => api.uploadAttachment(threadId, file)));
  const shots = await Promise.all(
    snapShots.map(async (shot) => {
      try {
        const kept = await api.uploadAttachment(threadId, shot.file);
        if (isSnapShotSource(shot.source)) {
          await api.attachmentSource(
            kept.id,
            sourceBodyToSend(shot.source, useUi.getState().snapshotIncludeAccessibility),
          );
        }
        return kept;
      } catch (failure) {
        await useSnapshot.getState().discard(shot.captureId);
        throw failure;
      }
    }),
  );
  return [...attached, ...shots].map((file) => file.id);
}
