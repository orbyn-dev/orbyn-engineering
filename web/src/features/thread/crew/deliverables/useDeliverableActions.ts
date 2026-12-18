import { useCallback, useState } from "react";
import { removeDeliverable, presentDeliverable } from "../session/sessionViewApi";

export type DeliverableOperation = "present" | "remove";

/**
 * Presents or removes one selected final file over the Person routes and refreshes the session
 * view on success. Errors keep the service's readable message; nothing is optimistically shown.
 */
export function useDeliverableActions(threadId: string, onChanged: () => void) {
  const [busy, setBusy] = useState<Record<string, DeliverableOperation | undefined>>({});
  const [errors, setErrors] = useState<Record<string, string | null>>({});
  const act = useCallback(async (operation: DeliverableOperation, path: string, taskId?: string) => {
    const key = operation + ":" + path;
    setBusy((previous) => ({ ...previous, [key]: operation }));
    setErrors((previous) => ({ ...previous, [key]: null }));
    try {
      if (operation === "present") await presentDeliverable(threadId, { task_id: taskId ?? "", path });
      else await removeDeliverable(threadId, { path });
      onChanged();
    } catch (failure) {
      const message = failure instanceof Error && failure.message
        ? failure.message
        : operation === "present"
          ? "Couldn't present this file."
          : "Couldn't remove this deliverable.";
      setErrors((previous) => ({ ...previous, [key]: message }));
    } finally {
      setBusy((previous) => ({ ...previous, [key]: undefined }));
    }
  }, [threadId, onChanged]);
  return {
    busy,
    errors,
    present: (taskId: string, path: string) => { void act("present", path, taskId); },
    remove: (path: string) => { void act("remove", path); },
  };
}
