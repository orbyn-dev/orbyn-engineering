import { api, ApiFailure } from "../../../api/client";
import { useUi } from "../../../product/state/ui";
import { isSnapShotSource, sourceBodyToSend } from "../types";

type LocalSnapshot = { file: File; source: unknown };

// A saved shelf can remount in another view while its original Send is still pending.
const sending = new WeakSet<File>();

/**
 * Only call at explicit Send, after the destination has admitted the draft.
 * Upload in order so a late removal can stop the rest of a batch. Keep the
 * caller's local files untouched until submission has actually succeeded.
 */
export async function withSnapshotUploads<T>(
  threadId: string,
  shots: readonly LocalSnapshot[],
  submit: (ids: string[]) => Promise<T>,
  stillCurrent: () => boolean,
  includeText = useUi.getState().snapshotIncludeAccessibility,
): Promise<T> {
  if (!shots.length) return submit([]);
  if (shots.some(({ file }) => sending.has(file))) {
    throw new ApiFailure("snapshot_busy", "This snapshot is already being sent.", 409);
  }
  const batch = shots.map(({ file, source }) => {
    if (!isSnapShotSource(source)) {
      throw new ApiFailure("invalid_snapshot", "Retake the invalid snapshot before sending.", 422);
    }
    return { file, source: sourceBodyToSend(source, includeText) };
  });
  const includesText = batch.some(({ source }) => source.accessible_text !== undefined);
  let revoked = false;
  const stop = includesText && useUi.subscribe((state) => {
    if (!state.snapshotIncludeAccessibility) revoked = true;
  });
  const checkDraft = () => {
    if (revoked || !stillCurrent() || (includesText && !useUi.getState().snapshotIncludeAccessibility)) {
      throw new ApiFailure("snapshot_changed", "The selection changed. Review it and send again.", 409);
    }
  };

  const ids: string[] = [];
  let submitted = false;
  for (const shot of batch) sending.add(shot.file);
  try {
    checkDraft();
    for (const shot of batch) {
      const kept = await api.uploadAttachment(threadId, shot.file);
      ids.push(kept.id);
      checkDraft();
      await api.attachmentSource(kept.id, shot.source);
      checkDraft();
    }
    submitted = true;
    return await submit(ids);
  } catch (failure) {
    // A lost run/queue response may already own these files. Never delete
    // an attachment after an uncertain admission.
    if (!submitted || snapshotRefused(failure)) await removeSnapshotUploads(ids);
    throw failure;
  } finally {
    if (stop) stop();
    for (const shot of batch) sending.delete(shot.file);
  }
}

export function snapshotRefused(error: unknown) {
  return error instanceof ApiFailure && error.status >= 400 && error.status < 500 && error.status !== 408;
}

/** DELETE checks ownership atomically. A missing or already-owned file is no longer ours to remove. */
export async function removeSnapshotUploads(ids: readonly string[]) {
  const removed = await Promise.allSettled(ids.map((id) => api.removeAttachment(id)));
  if (removed.some((result) => result.status === "rejected" &&
    !(result.reason instanceof ApiFailure && result.reason.status === 404))) {
    useUi.getState().pushToast("Couldn’t remove all uploaded snapshots from the service.", "failed");
  }
}
