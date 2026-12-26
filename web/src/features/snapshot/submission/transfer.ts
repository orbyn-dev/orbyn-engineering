import { api, ApiFailure } from "../../../api/client";
import { useConnection } from "../../../product/state/connection";
import { useSnapshot } from "../runtime";
import type { SnapShotDraft, SnapShotTarget } from "../types";

/** The regular channel post writes the mode, which would erase a concurrent change. */
export async function verifySnapshotMode(projectId: string, threadId: string, mode: "solo" | "team", pinned = true) {
  const saved = (await api.projectThreadModes(projectId, [threadId]))[threadId];
  const preview = useConnection.getState().crewPreview;
  if (mode === "solo" ? saved === "solo" || (!preview && saved === null) : preview && saved === "team") return;
  if (!pinned && saved === null && preview) {
    const label = mode === "team" ? "Team" : "Solo";
    throw new ApiFailure("destination_unset",
      `No mode is saved. When the conversation is idle, remove the capture, send a text-only message in ${label}, then retake the capture.`, 409);
  }
  throw new ApiFailure("destination_changed", "Check the conversation mode before sending this capture.", 409);
}

// Navigation may mount a different composer before the destination is ready.
function waitForTarget(scope: string): Promise<SnapShotTarget> {
  return new Promise((resolve, reject) => {
    const check = () => {
      const { target } = useSnapshot.getState();
      if (target?.scopeKey !== scope || !target.receiveBatch) return;
      clearTimeout(timer);
      unsubscribe();
      resolve(target);
    };
    const unsubscribe = useSnapshot.subscribe(check);
    const timer = setTimeout(() => {
      unsubscribe();
      reject(new Error("The destination composer did not open. Try again."));
    }, 5_000);
    check();
  });
}

/** The panel keeps its previews. Only the new object URLs belong to the composer. */
export async function transferSnapshots(
  threadId: string,
  drafts: SnapShotDraft[],
  prompt: string,
  isCurrent: () => boolean,
): Promise<void> {
  if (!threadId || !isCurrent()) throw new Error("The destination changed. Review the selection and try again.");
  const target = await waitForTarget(threadId);
  if (!isCurrent() || useSnapshot.getState().target !== target || target.scopeKey !== threadId || !target.receiveBatch) {
    throw new Error("The destination changed. Review the selection and try again.");
  }
  const copies: SnapShotDraft[] = [];
  try {
    for (const draft of drafts) copies.push({ ...draft, preview: URL.createObjectURL(draft.file) });
    await target.receiveBatch(copies, prompt);
  } catch (error) {
    for (const copy of copies) URL.revokeObjectURL(copy.preview);
    throw error;
  }
}
