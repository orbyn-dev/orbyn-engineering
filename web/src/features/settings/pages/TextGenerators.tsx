import { useState } from "react";
import { ChevronDown, Layers } from "lucide-react";
import type { ModelInfo } from "../../../generated/ModelInfo";
import type { TextModelReason } from "../../../generated/TextModelReason";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { ErrorState, Loading } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { NativeButton, NativeSelect, type NativeSelectOption } from "../../../ui/native";
import { Presence } from "../../../ui/Presence";
import { listTextGenerators, queryPreferences, updatePreferences } from "../api";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { settingsLabel } from "../settingsSearch";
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

function Row({ engine, project, chosen, resolved, reason, disabled, error, save }: {
  engine: TextGeneratorEngineWithCapabilities;
  project: boolean;
  chosen: string | null;
  resolved: string | null;
  reason: TextModelReason | null;
  disabled: boolean;
  error: string | null;
  save(model: string | null): void;
}) {
  const [anchor, setAnchor] = useState<{ x: number; y: number } | null>(null);
  const capability = textGeneratorCapability(engine);
  const unsupported = capability === "unsupported";
  const chosenLabel = modelLabel(engine.models, chosen);
  const automaticLabel = chosen === null ? modelLabel(engine.models, resolved) : null;
  const projectChoice = project && engine.project?.own === true;
  const items: MenuItem[] = [{
    label: "Automatic",
    selected: chosen === null,
    leadCheck: true,
    content: (
      <span className="menu-planned-row">
        <span>Automatic</span>
        {automaticLabel ? <span className="textgen-menu-right">{automaticLabel}</span> : null}
      </span>
    ),
    onSelect: () => {
      if (chosen !== null) save(null);
    },
  }, ...engine.models.map((model): MenuItem => {
    const tag = model.is_default ? "Default" : model.custom ? "Added in settings" : null;
    return {
      label: model.label,
      selected: chosen === model.id,
      leadCheck: true,
      content: (
        <span className="menu-planned-row">
          <span>{model.label}</span>
          {tag ? <span className="pill">{tag}</span> : null}
        </span>
      ),
      onSelect: () => {
        if (model.id !== chosen) save(model.id);
      },
    };
  })];
  return <>
    <SettingRow
      title={engine.name}
      tag={
        <span
          className={unsupported ? "pill textgen-capability-pill textgen-capability-unsupported" : "pill textgen-capability-pill"}
          data-capability={capability}
        >
          {capabilityLabel(capability)}
        </span>
      }
      description={sentence(engine, resolved, reason)}
      error={error ?? undefined}
      actions={projectChoice ? (
        <span className="setting-inheritance-actions" title="Set for this project">
          <span className="icon-btn textgen-scope-icon" role="img" aria-label="Set for this project" data-project-choice="true" data-overridden="true">
            <Layers size={12} aria-hidden />
          </span>
        </span>
      ) : undefined}>
      {unsupported ? (
        <Button small className="textgen-trigger" disabled>Not supported</Button>
      ) : engine.models.length === 0 ? (
        <Button small className="textgen-trigger" disabled>No models listed</Button>
      ) : (
        <Button small className="textgen-trigger" aria-haspopup="menu" aria-expanded={anchor !== null} disabled={disabled}
          onClick={(event) => {
            if (anchor) { setAnchor(null); return; }
            const box = event.currentTarget.getBoundingClientRect();
            setAnchor({ x: box.left, y: box.bottom + 4 });
          }}>
          <span className="textgen-trigger-label">{chosenLabel ?? "Automatic"}</span>
          <ChevronDown size={13} aria-hidden />
        </Button>
      )}
    </SettingRow>
    <Presence>
      {anchor ? <Menu x={anchor.x} y={anchor.y} label="Text generator model" items={items} onClose={() => setAnchor(null)} /> : null}
    </Presence>
  </>;
}

/** Shared hook for reading and saving per-provider utility (text generation) models in the current settings scope. */
function useTextGeneratorState() {
  const scope = useSettingsScope();
  const selection = scope?.query.selection;
  const project = selection?.kind === "checkout" ? selection.project_id : null;
  const preferenceScope = scope?.active ? scope.query : {};
  const list = useAsync(`text-generators:${project ?? "global"}`, (signal) => listTextGenerators(project, signal), { keep: true });
  const [selectedEngineId, setSelectedEngineId] = useState<string | null>(null);
  const [error, setError] = useState<{ engine: string; source: "unified" | "row"; message: string } | null>(null);
  const [saving, setSaving] = useState<string | null>(null);

  const save = (engine: TextGeneratorEngineWithCapabilities, model: string | null, source: "unified" | "row") => {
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
        setError({ engine: engine.engine, source, message: toFailure(failure).message });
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
    selection, project, list, engines, capableEngines, activeEngine, activeChoice, providerOptions, modelOptions,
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
  const rowError = error?.source === "unified" && error.engine === activeEngine.engine ? error.message : undefined;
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
              if (model !== activeChoice.chosen) save(activeEngine, model, "unified");
            }}
          />
        </div>
      </SettingRow>
    </SettingGroup>
  );
}

/** Settings › Threads: one model per engine for thread titles and source-control text. */
export function TextGenerators() {
  const {
    project, list, engines, activeEngine, activeChoice, providerOptions, modelOptions,
    setSelectedEngineId, error, saving, save,
  } = useTextGeneratorState();

  const heading = settingsLabel("threads-text-generators");
  return (
    <section className="setting-group text-generators" aria-labelledby="threads-text-generators">
      <h2 id="threads-text-generators" tabIndex={-1}>{heading}</h2>
      {list.status === "loading" ? <Loading label="Loading text generators" rows={3} /> : null}
      {list.status === "error" ? (
        <ErrorState title="Couldn’t load text generators" failure={list.error} onRetry={list.reload} />
      ) : null}
      {list.status === "ready" ? (
        <>
          <div className="setting-group-desc">
            Generates thread titles and commit/PR text. Automatic uses each engine’s small model.
          </div>
          {engines.length === 0 ? (
            <div className="textgen-empty">
              <p className="textgen-empty-title">No engine is on for this project</p>
              <p className="textgen-empty-desc">Titles and commit text need one. Turn an engine on in Providers.</p>
              <Button small onClick={() => navigate({ name: "settings", section: "providers" })}>Open Providers</Button>
            </div>
          ) : (
            <>
              {activeEngine && activeChoice ? (
                <>
                  <div className="textgen-unified" role="group" aria-label="Provider and model picker">
                    <div className="textgen-unified-field">
                      <span className="textgen-unified-label" aria-hidden="true">Provider (saved per provider)</span>
                      <NativeSelect
                        className="textgen-unified-select"
                        ariaLabel="Text generator provider"
                        options={providerOptions}
                        value={activeEngine.engine}
                        disabled={saving !== null}
                        onChange={(nextEngine) => setSelectedEngineId(nextEngine)}
                      />
                    </div>
                    <div className="textgen-unified-field">
                      <span className="textgen-unified-label" aria-hidden="true">Model for {activeEngine.name}</span>
                      <NativeSelect
                        className="textgen-unified-select"
                        ariaLabel="Text generator model"
                        options={modelOptions}
                        value={activeEngine.models.length === 0 ? "" : (activeChoice.chosen ?? "")}
                        disabled={saving !== null || activeEngine.models.length === 0}
                        onChange={(nextModel) => {
                          const model = nextModel === "" ? null : nextModel;
                          if (model !== activeChoice.chosen) save(activeEngine, model, "unified");
                        }}
                      />
                    </div>
                    <p className="textgen-unified-note">
                      Applies to threads running on {activeEngine.name}: {sentence(activeEngine, activeChoice.resolved, activeChoice.reason)}.
                    </p>
                  </div>
                  {error?.source === "unified" && error.engine === activeEngine.engine ? (
                    <p className="field-error textgen-unified-error" role="alert">{error.message}</p>
                  ) : null}
                </>
              ) : null}
              <AdvancedGroup id="textgen-overrides" label="Per-provider overrides">
                <div className="setting-list">
                  {engines.map((engine) => {
                    const { chosen, resolved, reason } = scopedTextGeneratorChoice(engine, project);
                    return <Row key={engine.engine} engine={engine} project={project !== null}
                      chosen={chosen} resolved={resolved} reason={reason}
                      disabled={saving !== null} error={error?.source === "row" && error.engine === engine.engine ? error.message : null}
                      save={(model) => save(engine, model, "row")} />;
                  })}
                </div>
              </AdvancedGroup>
            </>
          )}
        </>
      ) : null}
    </section>
  );
}
