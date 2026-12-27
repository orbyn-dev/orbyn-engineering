import { ApiFailure } from "../../../../api/client";
import { useRef, useState } from "react";
import { isOrbynHarnessEngine } from "../../../../product/engines/harnessModel";
import { effortOption, resolveModel, useModelStore } from "../../../../product/state/modelStore";
import { beginModelWrite, useLiveVoiceCallStore } from "../../../voice";
import { api } from "../../api";
import type { PermissionMode, Thread } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";

const choice = (thread: Thread) => thread.effort ?? thread.options?.["config:reasoning_effort"];
const key = (thread: Thread, model: string) => JSON.stringify([thread.project_id, thread.id, thread.engine, model]);
const listed = (engine: string, model: string | null) =>
  resolveModel(useModelStore.getState().byEngine[engine] ?? null, model);

function ensureCurrent(thread: Thread) {
  const current = useWorkspace.getState().threads[thread.id];
  if (!current || current.engine !== thread.engine || current.model !== thread.model || choice(current) !== choice(thread)) {
    throw new ApiFailure("selection_changed", "The selection changed. Pick again.", 409);
  }
}

/** Changes to the thread's access, effort and model, each reporting its own failure. */
export function useThreadSettings(thread: Thread, setError: (message: string | null) => void) {
  const putThread = useWorkspace((state) => state.putThread);
  const setPrefs = useUi((state) => state.setPrefs);
  const [pending, setPending] = useState<{ id: string; model: string | null; previous: string | null; effort: string }>();
  // Only thread overrides are remembered. A model's configured default stays in its profile.
  const overrides = useRef(new Map<string, string>());
  const remember = (source: Thread) => {
    if (!isOrbynHarnessEngine(source.engine) || !source.model) return;
    const id = key(source, source.model);
    const value = choice(source);
    if (!value || value === "default" || value === "auto") overrides.current.delete(id);
    else overrides.current.set(id, value);
  };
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
  const save = async (kind: "effort" | "model", write: () => Promise<Thread>) => {
    setError(null);
    let release: ((saved: boolean) => Promise<void>) | undefined;
    let finish: ((saved: boolean) => void) | undefined;
    try {
      if (kind === "model" || isOrbynHarnessEngine(thread.engine)) {
        finish = beginModelWrite(thread.id);
        release = await useLiveVoiceCallStore.getState().holdChiefInput(thread.id);
      }
      if (isOrbynHarnessEngine(thread.engine)) ensureCurrent(thread);
      const updated = await write();
      if (kind === "model") remember(thread);
      remember(updated);
      putThread(updated);
      finish?.(true);
      await release?.(isOrbynHarnessEngine(updated.engine));
      if (thread.lifecycle?.relation !== "side_chat") {
        setPrefs({ lastModel: { engine: updated.engine, model: updated.model, effort: updated.effort ?? null } });
      }
    } catch (failure) {
      finish?.(false);
      await release?.(false);
      setError(`Couldn't change the ${kind}. ${toFailure(failure).message}`);
    }
  };
  const setEffort = (effort: string) => save("effort", () =>
    api.patchThread(thread.id, { effort, ...clearLegacy }));
  const pickModel = async (next: { engine: string; model: string | null }, confirmReset = false) => {
    const harness = isOrbynHarnessEngine(next.engine) && next.engine === thread.engine;
    const model = harness ? listed(next.engine, next.model) : null;
    const effort = choice(thread);
    const reset = harness && effort && !effortOption(model)?.values.some((v) => v.id === effort);
    if (reset && !confirmReset && effort !== "default" && effort !== "auto") {
      setPending({ id: thread.id, previous: thread.model, model: next.model, effort });
      return;
    }
    setPending(undefined);
    await save("model", () => {
      if (next.engine !== thread.engine) return api.switchEngine(thread.id, next.engine, next.model);
      if (!harness) return api.patchThread(thread.id, next.model ? { model: next.model } : {});
      const target = listed(next.engine, next.model);
      if (!target && next.model) throw new ApiFailure("model_unavailable", "This model is unavailable. Pick another model.", 409);
      const previous = next.model === thread.model ? effort : next.model && overrides.current.get(key(thread, next.model));
      const restored = previous && effortOption(target)?.values.some((v) => v.id === previous) ? previous : "";
      return api.patchThread(thread.id, { model: next.model ?? "", ...clearLegacy, effort: restored });
    });
  };
  const effortReset = pending && pending.id === thread.id && pending.previous === thread.model &&
    pending.effort === choice(thread) && isOrbynHarnessEngine(thread.engine) ? {
      title: "Switch models and change effort?",
      children: `The new model doesn’t offer “${pending.effort}”. Your draft and attachments will stay here.`,
      confirmLabel: "Switch model",
      onClose: () => setPending(undefined),
      onConfirm: () => pickModel({ engine: thread.engine, model: pending.model }, true),
    } : null;
  return { putThread, setAccess, setEffort, pickModel, effortReset };
}
