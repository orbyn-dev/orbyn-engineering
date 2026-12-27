import { useState } from "react";
import { isOrbynHarnessEngine } from "../../../../product/engines/harnessModel";
import { effortOption, resolveModel, useModelStore } from "../../../../product/state/modelStore";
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
  const [pending, setPending] = useState<{ id: string; model: string | null; previous: string | null; effort: string }>();
  const legacy = thread.options?.["config:reasoning_effort"];
  const clearLegacy = legacy && isOrbynHarnessEngine(thread.engine) ? { options: { "config:reasoning_effort": "" } } : {};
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
      putThread(await api.patchThread(thread.id, { effort, ...clearLegacy }));
      if (thread.lifecycle?.relation !== "side_chat") setPrefs({ lastModel: { engine: thread.engine, model: thread.model, effort } });
    } catch (failure) {
      setError(`Couldn't change the effort. ${toFailure(failure).message}`);
    }
  };
  const pickModel = async (next: { engine: string; model: string | null }, confirmReset = false) => {
    const harness = isOrbynHarnessEngine(next.engine) && next.engine === thread.engine;
    const model = harness ? resolveModel(useModelStore.getState().byEngine[next.engine] ?? null, next.model) : null;
    const effort = thread.effort || legacy;
    const reset = harness && effort && !effortOption(model)?.values.some((v) => v.id === effort);
    if (reset && !confirmReset && effort !== "default" && effort !== "auto") {
      setPending({ id: thread.id, previous: thread.model, model: next.model, effort });
      return;
    }
    setError(null);
    let release: ((saved: boolean) => Promise<void>) | undefined;
    let finish: ((saved: boolean) => void) | undefined;
    try {
      finish = beginModelWrite(thread.id);
      const call = useLiveVoiceCallStore.getState();
      release = await call.holdChiefInput(thread.id);
      const updated =
        next.engine === thread.engine
          ? await api.patchThread(thread.id, harness
            ? { model: next.model ?? "", ...clearLegacy, ...(effort ? { effort: reset ? "" : effort } : {}) }
            : next.model ? { model: next.model } : {})
          : await api.switchEngine(thread.id, next.engine, next.model);
      putThread(updated);
      finish(true);
      await release(updated.engine === "orbyn-harness");
      if (thread.lifecycle?.relation !== "side_chat") setPrefs({ lastModel: { ...next, effort: updated.effort ?? null } });
    } catch (failure) {
      finish?.(false);
      await release?.(false);
      setError(`Couldn't change the model. ${toFailure(failure).message}`);
    }
  };
  const effortReset = pending && pending.id === thread.id && pending.previous === thread.model &&
    pending.effort === (thread.effort || legacy) && isOrbynHarnessEngine(thread.engine) ? {
      title: "Use the new model’s default effort?",
      children: `The new model doesn’t offer “${pending.effort}”. Your draft and attachments will stay here.`,
      confirmLabel: "Switch model",
      onClose: () => setPending(undefined),
      onConfirm: () => pickModel({ engine: thread.engine, model: pending.model }, true),
    } : null;
  return { putThread, setAccess, setEffort, pickModel, effortReset };
}
