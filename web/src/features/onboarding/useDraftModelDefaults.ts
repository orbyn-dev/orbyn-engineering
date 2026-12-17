import { useEffect, useState } from "react";
import { readPreferences } from "./api";
import type { EngineStatus, LimitsOverview, PreferenceView } from "../../api/types";
import { useUi } from "../../product/state/ui";
import { toFailure } from "../../lib/useAsync";
import { readCachedLimits } from "../../lib/limitsStore";
import { chooseDraftEngine } from "../../product/engines/draftEngine";
import {
  exhaustedUsageWindow,
  resolveNewThreadModelSelection,
  type DraftModelFallback,
  type DraftSelectionChoice,
} from "../usage";

export type { DraftModelFallback };

type Choice = DraftSelectionChoice;
type Defaults = {
  engine: string;
  model: string;
  effort: string;
  disabled: string[];
  fallbackEngine: string;
  fallbackModel: string;
  fallbackEffort: string;
};

export interface DraftModelDefaultsResult {
  installed: EngineStatus[];
  engine: EngineStatus | null;
  model: string | null;
  effort: string | null;
  explicit: boolean;
  overridden: boolean;
  loading: boolean;
  error: string | null;
  fallback?: DraftModelFallback | null;
  choose(choice: Choice): void;
  reload(): void;
}

function readDefaults(views: PreferenceView[]): Defaults {
  const engine = views.find((view) => view.key === "default_engine")?.value;
  const model = views.find((view) => view.key === "default_model")?.value;
  // An older service has no default effort; that reads as the model's own default.
  const effort = views.find((view) => view.key === "default_effort")?.value ?? "";
  const disabled = views.find((view) => view.key === "disabled_engines")?.value;
  const fallbackEngineRaw = views.find((view) => view.key === "fallback_engine")?.value;
  const fallbackModelRaw = views.find((view) => view.key === "fallback_model")?.value;
  const fallbackEffortRaw = views.find((view) => view.key === "fallback_effort")?.value;
  if (
    typeof engine !== "string" ||
    typeof model !== "string" ||
    typeof effort !== "string" ||
    !Array.isArray(disabled) ||
    !disabled.every((value) => typeof value === "string")
  ) {
    throw new Error("Model defaults are unavailable.");
  }
  return {
    engine,
    model,
    effort,
    disabled,
    fallbackEngine: typeof fallbackEngineRaw === "string" ? fallbackEngineRaw : "",
    fallbackModel: typeof fallbackModelRaw === "string" ? fallbackModelRaw : "",
    fallbackEffort: typeof fallbackEffortRaw === "string" ? fallbackEffortRaw : "",
  };
}

/** A default read and an explicit choice each belong to one physical draft project. */
export function useDraftModelDefaults(
  projectId: string | null,
  engines: EngineStatus[] | null,
  remembered: Choice | null,
  chief?: Choice | null,
): DraftModelDefaultsResult {
  const chiefKey = chief
    ? JSON.stringify([chief.engine, chief.model ?? null, chief.effort ?? null, chief.options ?? {}])
    : null;
  const [loaded, setLoaded] = useState<{ revision: number; scope: string | null; defaults: Defaults | null; error: string | null } | null>(null);
  const [picked, setPicked] = useState<{ scope: string | null; chiefKey: string | null; choice: Choice } | null>(null);
  const [attempt, setAttempt] = useState(0);
  // Settings stays open over a mounted draft, so a saved default must be read again.
  const revision = useUi((state) => state.preferencesRevision);
  useEffect(() => {
    const controller = new AbortController();
    setLoaded(null);
    readPreferences(projectId, controller.signal).then((views) => {
      if (!controller.signal.aborted) setLoaded({ revision, scope: projectId, defaults: readDefaults(views), error: null });
    }).catch((error: unknown) => {
      if (!controller.signal.aborted) setLoaded({
        revision,
        scope: projectId,
        defaults: null,
        error: error instanceof Error && !("code" in error) ? error.message : toFailure(error).message,
      });
    });
    return () => controller.abort();
  }, [projectId, attempt, revision]);
  const current = loaded?.scope === projectId && loaded.revision === revision ? loaded : null;
  const defaults = current?.defaults;
  const userPicked = picked?.scope === projectId && picked.chiefKey === chiefKey ? picked.choice : null;
  const explicit = userPicked ?? chief ?? null;
  const overridden = userPicked !== null;
  const installed = (engines ?? []).filter(
    (engine) => engine.installed && (!chief || engine.auth !== "logged_out") && !defaults?.disabled.includes(engine.id),
  );
  // A configured provider is deliberate. Its disappearance must not select another provider.
  const wanted = explicit?.engine ?? (defaults?.engine || remembered?.engine || null);
  const deliberate = explicit !== null || !!defaults?.engine;
  const baseEngine = deliberate
    ? installed.find((entry) => entry.id === wanted) ?? null
    : chooseDraftEngine(installed, wanted, false);
  const baseModel = explicit
    ? explicit.model
    : defaults?.model ? defaults.model : remembered && remembered.engine === baseEngine?.id ? remembered.model : null;
  // The project's default effort belongs to its default model and wins over what was last chosen with it.
  const defaultEffort = defaults?.model && baseModel === defaults.model && defaults.effort ? defaults.effort : null;
  const baseEffort = explicit
    ? explicit.effort
    : defaultEffort ?? (remembered && remembered.engine === baseEngine?.id && remembered.model === baseModel ? remembered.effort : null);

  const limitsOverview = readCachedLimits<LimitsOverview>("overview");
  const now = Date.now();
  const preferredFallback: Choice | null = defaults?.fallbackEngine
    ? {
        engine: defaults.fallbackEngine,
        model: defaults.fallbackModel || null,
        effort: defaults.fallbackEffort || null,
      }
    : null;
  const autoFallbackCandidate =
    baseEngine && limitsOverview
      ? installed.find(
          (entry) =>
            entry.id !== baseEngine.id &&
            entry.auth !== "logged_out" &&
            !exhaustedUsageWindow(
              entry,
              limitsOverview.engines.find((item) => item.engine === entry.id),
              now,
              undefined,
            ),
        ) ?? null
      : null;
  const defaultChoice: Choice | null = baseEngine
    ? { engine: baseEngine.id, model: baseModel, effort: baseEffort }
    : null;
  const autoFallbackChoice: Choice | null = autoFallbackCandidate
    ? { engine: autoFallbackCandidate.id, model: null, effort: null }
    : null;

  let resolved =
    current && defaultChoice && limitsOverview
      ? resolveNewThreadModelSelection({
          explicit: explicit !== null,
          defaultSelection: defaultChoice,
          fallbackSelection: preferredFallback ?? autoFallbackChoice,
          engines: installed,
          limitsOverview,
          now,
          disabledEngines: defaults?.disabled ?? [],
        })
      : { selection: defaultChoice, fallback: null };

  if (current && defaultChoice && limitsOverview && !resolved.fallback && preferredFallback && autoFallbackChoice) {
    resolved = resolveNewThreadModelSelection({
      explicit: explicit !== null,
      defaultSelection: defaultChoice,
      fallbackSelection: autoFallbackChoice,
      engines: installed,
      limitsOverview,
      now,
      disabledEngines: defaults?.disabled ?? [],
    });
  }

  const engine = resolved.fallback
    ? installed.find((entry) => entry.id === resolved.selection?.engine) ?? baseEngine
    : baseEngine;
  const model = resolved.fallback ? (resolved.selection?.model ?? null) : baseModel;
  const effort = resolved.fallback ? (resolved.selection?.effort ?? null) : baseEffort;

  return {
    installed,
    engine,
    model,
    effort,
    explicit: explicit !== null,
    overridden,
    loading: current === null,
    error:
      current?.error ??
      (current && deliberate && !baseEngine
        ? chief && !overridden
          ? "Chief of Staff is unavailable. Check the provider in Crew settings."
          : "The selected default provider is unavailable for this project. Choose another model."
        : null),
    fallback: resolved.fallback,
    choose: (choice: Choice) => setPicked({ scope: projectId, chiefKey, choice }),
    reload: () => setAttempt((value) => value + 1),
  };
}
