import { beginModelWrite, useLiveVoiceCallStore } from "../../../voice";
import { api } from "../../api";
import type { PermissionMode, Thread } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";

/** Changes to the thread's access, effort and model, each reporting its own failure. */
export function useThreadSettings(thread: Thread, setError: (message: string | null) => void) {
  const putThread = useWorkspace((state) => state.putThread);
  const setPrefs = useUi((state) => state.setPrefs);
  const setAccess = async (mode: PermissionMode) => {
    setError(null);
    try {
      putThread(await api.patchThread(thread.id, { permission_mode: mode }));
    } catch (failure) {
      setError(`Couldn't change access. ${toFailure(failure).message}`);
    }
  };
  const setEffort = async (effort: string) => {
    setError(null);
    try {
      putThread(await api.patchThread(thread.id, { effort }));
      if (thread.lifecycle?.relation !== "side_chat") setPrefs({ lastModel: { engine: thread.engine, model: thread.model, effort } });
    } catch (failure) {
      setError(`Couldn't change the effort. ${toFailure(failure).message}`);
    }
  };
  const pickModel = async (next: { engine: string; model: string | null }) => {
    setError(null);
    let release: ((model: string | null) => Promise<void>) | undefined;
    let finish: ((saved: boolean) => void) | undefined;
    try {
      finish = beginModelWrite(thread.id);
      const call = useLiveVoiceCallStore.getState();
      release = await call.holdChiefInput(thread.id);
      const updated =
        next.engine === thread.engine
          ? await api.patchThread(thread.id, next.model ? { model: next.model } : {})
          : await api.switchEngine(thread.id, next.engine, next.model);
      putThread(updated);
      finish(true);
      await release(updated.engine === "orbyn-harness" ? updated.model : null);
      if (thread.lifecycle?.relation !== "side_chat") setPrefs({ lastModel: { ...next, effort: updated.effort ?? null } });
    } catch (failure) {
      finish?.(false);
      await release?.(null);
      setError(`Couldn't change the model. ${toFailure(failure).message}`);
    }
  };
  return { putThread, setAccess, setEffort, pickModel };
}
