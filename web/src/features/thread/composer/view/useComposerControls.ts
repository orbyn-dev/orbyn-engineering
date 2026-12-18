import { useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import type { EngineStatus, QueuedMessage, Thread } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { isUnmanaged } from "../../../../product/engines/unmanaged";
import { effortOption, effortSelectedValue, resolveModel, useEngineModels } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { api } from "../../api";
import { accessViewOf, neverAsks, offeredModes, shownAccess, useTraitsMenu } from "../chips/ComposerTraits";
import { controlsMenuItems } from "../chips/controlsMenu";
import { useThreadSettings } from "../chips/useThreadSettings";
import { MENU_LIFT, NARROW_BAR, TIGHT_BAR, WIDE } from "../composerConstants";
import { useComposerCommands } from "./useComposerCommands";

export function useComposerControls({
  side,
  thread,
  engine,
  busy,
  canSteer,
  canSend,
  gateRefused,
  field,
  queued,
  stash,
  send,
  reloadQueue,
  setError,
}: {
  side: boolean;
  thread: Thread;
  engine: EngineStatus | null;
  busy: boolean;
  canSteer: boolean;
  canSend: boolean;
  gateRefused: boolean;
  field: RefObject<HTMLTextAreaElement | null>;
  queued: QueuedMessage[] | null;
  stash: () => void;
  send: (followUp?: "default" | "opposite") => Promise<boolean>;
  reloadQueue: () => void;
  setError: (message: string | null) => void;
}) {
  const setDraft = useUi((state) => state.setDraft);
  const bar = useRef<HTMLDivElement>(null);
  const [narrowBar, setNarrowBar] = useState(false);
  const [tightBar, setTightBar] = useState(false);
  const [overflow, setOverflow] = useState<{ x: number; y: number } | null>(null);
  const openOverflow = (element: HTMLElement) => {
    const rect = element.getBoundingClientRect();
    setOverflow({ x: rect.left, y: rect.top - MENU_LIFT });
  };
  useLayoutEffect(() => {
    const element = bar.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => {
      const width = entry?.contentRect.width ?? WIDE;
      const busyExtra = busy ? 38 : 0;
      setNarrowBar(width < NARROW_BAR + busyExtra);
      const tight = width < TIGHT_BAR + busyExtra;
      setTightBar(tight);
      element.toggleAttribute("data-fold-crew", tight);
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [busy]);

  const { putThread, setAccess, setEffort, pickModel } = useThreadSettings(thread, setError);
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
  const model = resolveModel(models, thread.model);
  const effortLevel = effortSelectedValue(model, thread.effort ?? null, thread.options);
  const effortShown = effortOption(model) !== null;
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
    access: unmanaged || accessView.locked ? null : access,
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
    canSteer,
    unmanaged,
    canSend,
    field,
    queued,
    traits,
    stash,
    send,
    reloadQueue,
    setDraft,
    setEffort,
    onOption: setOption,
    setError,
  });

  const overflowItems = overflow
    ? controlsMenuItems({
        thread,
        model,
        engineName,
        effortShown,
        effortLevel,
        busy,
        unmanaged,
        access,
        accessView,
        traits,
        hasFutures: tightBar && Boolean(bar.current?.querySelector('button[aria-label="Explore consequences"]')),
        hasCounterexamples: tightBar && Boolean(bar.current?.querySelector('button[aria-label="Counterexamples"]')),
      })
    : null;

  return {
    bar,
    narrowBar,
    tightBar,
    overflow,
    setOverflow,
    openOverflow,
    overflowItems,
    unmanaged,
    access,
    engineName,
    accessView,
    installed,
    branch,
    branchPending,
    model,
    traits,
    pickModel,
  };
}
