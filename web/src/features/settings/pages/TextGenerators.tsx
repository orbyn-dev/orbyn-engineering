import { useState } from "react";
import type { ModelInfo } from "../../../generated/ModelInfo";
import type { TextModelReason } from "../../../generated/TextModelReason";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { NativeButton, NativeSelect, type NativeSelectOption } from "../../../ui/native";
import { listTextGenerators, queryPreferences, updatePreferences } from "../api";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import {
  capabilityLabel,
  defaultTextGeneratorEngine,
  isCapableTextGenerator,
  scopedTextGeneratorChoice,
  TEXT_GENERATOR_MODELS,
  textGeneratorCapability,
  textGeneratorChange,
  type TextGeneratorEngineWithCapabilities,
} from "./textGeneratorModels";
import "./textGenerators.css";

const modelLabel = (models: ModelInfo[], id: string | null) =>
  id === null ? null : models.find((model) => model.id === id)?.label ?? id;

function sentence(engine: TextGeneratorEngineWithCapabilities, resolved: string | null, reason: TextModelReason | null) {
  if (textGeneratorCapability(engine) === "unsupported") {
    return "This provider does not support one-shot titles or writing";
  }
  if (reason === "chosen") return "Your choice";
  if (reason === "legacy") return `${modelLabel(engine.models, resolved) ?? resolved ?? "Title model"} · from Title model`;
  if (reason === "small") return `${modelLabel(engine.models, resolved) ?? resolved ?? "Small model"} · the engine’s small model`;
  if (reason === "thread") return "The thread’s own model writes";
  return engine.models.length === 0
    ? "The engine returned no model list · the thread’s own model writes"
    : "No small model listed · the thread’s own model writes";
}

/** Shared hook for reading and saving per-provider utility (text generation) models in the current settings scope. */
function useTextGeneratorState() {
  const scope = useSettingsScope();
  const selection = scope?.query.selection;
  const project = selection?.kind === "checkout" ? selection.project_id : null;
  const preferenceScope = scope?.active ? scope.query : {};
  const list = useAsync(`text-generators:${project ?? "global"}`, (signal) => listTextGenerators(project, signal), { keep: true });
  const [selectedEngineId, setSelectedEngineId] = useState<string | null>(null);
  const [error, setError] = useState<{ engine: string; message: string } | null>(null);
  const [saving, setSaving] = useState<string | null>(null);

  const save = (engine: TextGeneratorEngineWithCapabilities, model: string | null) => {
    setError(null);
    setSaving(engine.engine);
    void (async () => {
      let wrote = false;
      try {
        const current = await queryPreferences({ scope: preferenceScope, keys: [TEXT_GENERATOR_MODELS] });
        const change = textGeneratorChange(current, preferenceScope, project, engine.engine, model);
        if (!change) return;
        wrote = true;
        await updatePreferences(change);
        useUi.getState().bumpPreferencesRevision();
      } catch (failure) {
        setError({ engine: engine.engine, message: toFailure(failure).message });
      } finally {
        setSaving(null);
        if (wrote) list.reload();
      }
    })();
  };

  const engines: TextGeneratorEngineWithCapabilities[] = list.status === "ready" ? list.data.engines : [];
  const capableEngines = engines.filter(isCapableTextGenerator);
  const activeEngine = (selectedEngineId !== null
    ? capableEngines.find((engine) => engine.engine === selectedEngineId)
    : undefined) ?? defaultTextGeneratorEngine(capableEngines, project);
  const activeChoice = activeEngine ? scopedTextGeneratorChoice(activeEngine, project) : null;
  const providerOptions: NativeSelectOption[] = capableEngines.map((engine) => ({
    value: engine.engine,
    label: engine.name,
    description: capabilityLabel(textGeneratorCapability(engine)),
  }));
  const modelOptions: NativeSelectOption[] = (() => {
    if (!activeEngine || !activeChoice) return [];
    if (activeEngine.models.length === 0) {
      return [{ value: "", label: "No models listed", disabled: true }];
    }
    const automaticLabel = activeChoice.chosen === null ? modelLabel(activeEngine.models, activeChoice.resolved) : null;
    const options: NativeSelectOption[] = [
      { value: "", label: "Automatic", description: automaticLabel ?? undefined },
      ...activeEngine.models.map((model): NativeSelectOption => ({
        value: model.id,
        label: model.label,
        description: model.is_default ? "Default" : model.custom ? "Added in settings" : undefined,
      })),
    ];
    if (activeChoice.chosen !== null && !activeEngine.models.some((model) => model.id === activeChoice.chosen)) {
      options.push({ value: activeChoice.chosen, label: activeChoice.chosen });
    }
    return options;
  })();

  return {
    selection, list, capableEngines, activeEngine, activeChoice, providerOptions, modelOptions,
    setSelectedEngineId, error, saving, save,
  };
}

/** Compact Utility model row for Settings › Providers › Model defaults. */
export function UtilityModelRow() {
  const {
    selection, list, capableEngines, activeEngine, activeChoice, providerOptions, modelOptions,
    setSelectedEngineId, error, saving, save,
  } = useTextGeneratorState();
  if (list.status === "loading" && !list.data) return null;
  if (list.status === "error" && !list.data) {
    return (
      <SettingGroup>
        <SettingRow
          title="Utility model"
          description="Fast model for thread titles and commit/PR text."
          error={list.error.message}
        >
          <NativeButton size="sm" onClick={list.reload}>Retry</NativeButton>
        </SettingRow>
      </SettingGroup>
    );
  }
  if (!activeEngine || !activeChoice) return null;
  const isProjectGroup = selection?.kind === "project_group";
  const activeNote = sentence(activeEngine, activeChoice.resolved, activeChoice.reason);
  const rowError = error && error.engine === activeEngine.engine ? error.message : undefined;
  const description = isProjectGroup
    ? `Applies globally (choose a specific checkout to override). Currently ${activeEngine.name} (${activeNote}).`
    : `Fast model for thread titles and commit/PR text for ${activeEngine.name} (${activeNote}). Saved per provider.`;
  return (
    <SettingGroup>
      <SettingRow
        title="Utility model"
        description={description}
        error={rowError}
      >
        <div className="textgen-compact-controls" role="group" aria-label="Utility model picker">
          {capableEngines.length > 1 ? (
            <NativeSelect
              className="textgen-compact-select"
              ariaLabel="Utility model provider"
              options={providerOptions}
              value={activeEngine.engine}
              disabled={isProjectGroup || saving !== null}
              onChange={(nextEngine) => setSelectedEngineId(nextEngine)}
            />
          ) : null}
          <NativeSelect
            className="textgen-compact-select"
            ariaLabel="Utility model"
            options={modelOptions}
            value={activeEngine.models.length === 0 ? "" : (activeChoice.chosen ?? "")}
            disabled={isProjectGroup || saving !== null || activeEngine.models.length === 0}
            onChange={(nextModel) => {
              const model = nextModel === "" ? null : nextModel;
              if (model !== activeChoice.chosen) save(activeEngine, model);
            }}
          />
        </div>
      </SettingRow>
    </SettingGroup>
  );
}
