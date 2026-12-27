import { useMemo, useRef, type RefObject } from "react";
import { isOrbynHarnessEngine } from "../../../../product/engines/harnessModel";
import type { EngineModels, EngineStatus, QueuedMessage, Thread } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { neverAsks, offeredModes, shownAccess } from "../../../../product/composer/access";
import { isUnmanaged } from "../../../../product/engines/unmanaged";
import { effortOption, effortSelectedValue, resolveModel, useEngineModels } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { api } from "../../api";
import { accessViewOf, useTraitsMenu } from "../chips/ComposerTraits";
import { useThreadSettings } from "../chips/useThreadSettings";
import { useComposerCommands } from "./useComposerCommands";

export function composerModel(models: EngineModels | null, selected: string | null, inherited?: string | null) {
  const id = selected ?? inherited ?? null;
  return isOrbynHarnessEngine(models?.engine) && id === null ? null : resolveModel(models, id);
}

export function useComposerControls({
  side,
  inheritedModel,
  thread,
  engine,
  busy,
  serviceDown,
  canSteer,
  canSend,
  gateRefused,
  editingQueue,
  steeringQueue,
  isEditingQueue,
  isReorderingQueue,
  isSteeringQueue,
  acquireSteerQueue,
  field,
  queued,
  stash,
  send,
  stop,
  reloadQueue,
  setError,
}: {
  side: boolean;
  inheritedModel?: string | null;
  thread: Thread;
  engine: EngineStatus | null;
  busy: boolean;
  serviceDown: boolean;
  canSteer: boolean;
  canSend: boolean;
  gateRefused: boolean;
  editingQueue: boolean;
  steeringQueue: boolean;
  isEditingQueue: () => boolean;
  isReorderingQueue: () => boolean;
  isSteeringQueue: () => boolean;
  acquireSteerQueue: () => (() => void) | null;
  field: RefObject<HTMLTextAreaElement | null>;
  queued: QueuedMessage[] | null;
  stash: () => void;
  send: (followUp?: "default" | "opposite") => Promise<boolean>;
  stop: () => Promise<void>;
  reloadQueue: () => void;
  setError: (message: string | null) => void;
}) {
  const plus = useRef<HTMLButtonElement>(null);
  const { putThread, setAccess, setEffort, pickModel, effortReset } = useThreadSettings(thread, setError, inheritedModel);
  const unmanaged = isUnmanaged(engine);
  const access = shownAccess(engine, thread.lifecycle?.permission_mode ?? "full_access");
  const engineName = engine?.name ?? thread.engine;
  const accessView = accessViewOf(
    !unmanaged && neverAsks(engine),
    engine?.id ?? thread.engine,
    engineName,
    thread.lifecycle?.permission_mode ?? "full_access",
    access,
    gateRefused,
  );
  const allEngines = useWorkspace((state) => state.engines.data);
  const installed = useMemo(() => (allEngines ?? []).filter((entry) => entry.installed), [allEngines]);
  const projectBranch = useWorkspace(
    (state) => state.managed.data?.targets.find((t) => t.project_id === thread.project_id)?.branch ?? null,
  );
  const branch = thread.worktree?.branch ?? projectBranch;
  // Until the workspace status names the branch, a Git project keeps its place.
  const branchPending = useWorkspace(
    (state) =>
      !thread.worktree &&
      state.managed.data === null &&
      state.managed.error === null &&
      (state.projects.data?.find((project) => project.id === thread.project_id)?.is_git ?? false),
  );
  const models = useEngineModels(thread.engine);
  const model = composerModel(models, thread.model ?? null, inheritedModel);
  const effortLevel = effortSelectedValue(model, thread.effort ?? null, thread.options);
  const effortShown = !!effortOption(model)?.values.length;
  const canPickAccess = !busy && !unmanaged && !!thread.lifecycle && !accessView.locked;
  const setOption = (option: string, value: string) => {
    setError(null);
    api.patchThread(thread.id, { options: { [option]: value } }).then(putThread, (failure: unknown) => {
      setError(`Couldn't change that. ${toFailure(failure).message}`);
    });
  };
  const traits = useTraitsMenu({
    model,
    effort: thread.effort ?? null,
    extras: thread.options ?? {},
    access: canPickAccess ? access : null,
    modes: offeredModes(engine),
    onEffort: (value) => void setEffort(value),
    onOption: setOption,
    onAccess: (mode) => void setAccess(mode),
  });
  useComposerCommands({
    side,
    thread,
    model,
    busy,
    serviceDown,
    canSteer,
    canPickAccess,
    effortShown,
    canSend,
    editingQueue,
    steeringQueue,
    isEditingQueue,
    isReorderingQueue,
    isSteeringQueue,
    acquireSteerQueue,
    field,
    queued,
    traits,
    plus,
    stash,
    send,
    stop,
    reloadQueue,
    setEffort,
    onOption: setOption,
    setError,
  });

  return {
    plus,
    unmanaged,
    access,
    engineName,
    accessView,
    installed,
    branch,
    branchPending,
    model,
    effortShown,
    effortLevel,
    traits,
    pickModel,
    effortReset,
  };
}
