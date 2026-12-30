import { useEffect, useRef, useState } from "react";
import { queryPreferences, updatePreferences } from "../api";
import type { ProjectScopesQuery } from "../../../generated/ProjectScopesQuery";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { UnmanagedLabel } from "../../../product/engines/UnmanagedLabel";
import { askBeforeFollowOn, isUnmanaged } from "../../../product/engines/unmanaged";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { NativeButton, NativeSelect, StatusPill } from "../../../ui/native";
import { ErrorState, Loading } from "../../../product/ui/states";
import { ModelPickerTrigger } from "../../thread";
import { useEngineModels, useModelStore } from "../../../product/state/modelStore";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { hasActiveInheritance, PreferenceInheritance } from "../rows/PreferenceInheritance";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { LABEL_TEXT } from "../providers/providerLabels";
import { ModelResetReview } from "./ModelResetReview";
import { MODEL_DEFAULT_KEYS, modelDefaultChange, type DefaultModelChoice } from "./modelDefaultChange";

type Edit = DefaultModelChoice | "inherit" | { reset: string[] };

export function ProjectModelDefaults({ query, disabled = false }: { query: ProjectScopesQuery; disabled?: boolean }) {
  return <ModelDefaults key={JSON.stringify(query)} query={query} disabled={disabled} />;
}

function ModelDefaults({ query, disabled }: { query: ProjectScopesQuery; disabled: boolean }) {
  const scope = useSettingsScope();
  const engines = useWorkspace((state) => state.engines.data) ?? [];
  const modelsByEngine = useModelStore((state) => state.byEngine);
  const preferencesRevision = useUi((state) => state.preferencesRevision);
  const result = useAsync(`project-model-defaults:${preferencesRevision}:${JSON.stringify(query)}`, (signal) => queryPreferences({ scope: query, keys: MODEL_DEFAULT_KEYS }, signal), { keep: true });
  const [draft, setDraft] = useState<Edit | null>(null);
  const [review, setReview] = useState<"inherit" | { reset: string[] } | null>(null);
  const [saving, setSaving] = useState(false);
  const [conflict, setConflict] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const data = result.data;
  const rows = MODEL_DEFAULT_KEYS.map((key) => data?.rows.find((row) => row.key === key));
  const [engineRow, modelRow, effortRow, optionsRow] = rows;
  const unavailable = !data || rows.some((row) => !row) || data.catalog.selection.kind === "unavailable";
  const blocked = disabled || saving || result.status !== "ready" || result.refreshing || unavailable || conflict;
  const commit = async (edit: Edit) => {
    if (pending.current || blocked || !data) return;
    pending.current = true;
    setSaving(true); setDraft(edit); setError(null);
    try {
      const changed = await updatePreferences(modelDefaultChange(data, query, edit));
      useUi.getState().bumpPreferencesRevision();
      if (mounted.current) { result.setData(changed); setDraft(null); }
    } catch (failure) {
      if (mounted.current) {
        const reason = toFailure(failure);
        setError(reason.message); setConflict(reason.status === 409);
      }
    } finally {
      pending.current = false;
      if (mounted.current) setSaving(false);
    }
  };
  if (result.status === "loading") return <Loading label="Loading model defaults" rows={1} />;
  if (result.status === "error" && !data) return <ErrorState title="Couldn't load model defaults" failure={result.error} onRetry={result.reload} />;
  if (!data || !engineRow || !modelRow || !effortRow || !optionsRow) return <p className="field-error" role="alert">Model defaults are unavailable.</p>;
  const all = data.catalog.selection.kind === "all_projects";
  const mixed = engineRow.mixed || modelRow.mixed;
  const tuningMixed = mixed || effortRow.mixed || optionsRow.mixed;
  const savedOptions = optionsRow.value && typeof optionsRow.value === "object" && !Array.isArray(optionsRow.value)
    ? Object.fromEntries(Object.entries(optionsRow.value).filter((entry): entry is [string, string] => typeof entry[1] === "string"))
    : {};
  const selected: Required<DefaultModelChoice> = draft !== null && typeof draft === "object" && "engine" in draft
    ? { effort: null, options: {}, ...draft } : {
      engine: typeof engineRow.value === "string" ? engineRow.value : "",
      model: typeof modelRow.value === "string" && modelRow.value ? modelRow.value : null,
      effort: typeof effortRow.value === "string" && effortRow.value ? effortRow.value : null,
      options: savedOptions,
    };
  const representative = engines.find((engine) => engine.id === selected.engine) ?? engines.find((engine) => engine.installed);
  const missingProvider = selected.engine !== "" && !engines.some((engine) => engine.id === selected.engine);
  const selectedEngine = selected.engine === "" || missingProvider
    ? null : engines.find((engine) => engine.id === selected.engine) ?? null;
  const unmanagedDefault = isUnmanaged(selectedEngine) ? selectedEngine : null;
  const unmanagedSentence = unmanagedDefault
    ? askBeforeFollowOn(unmanagedDefault.id, unmanagedDefault.name,
      "and new threads on it carry no access control.", "New threads on it carry no access control.")
    : null;
  const listedModel = representative && modelsByEngine[representative.id]?.models.some((model) => model.id === selected.model);
  const triggerLabel = mixed && !draft ? "Mixed"
    : missingProvider ? [selected.engine, selected.model].filter(Boolean).join(" / ")
    : !selected.model ? "Automatic" : !listedModel ? selected.model : undefined;
  const inheritance = (row: NonNullable<(typeof rows)[number]>, title: string) => <PreferenceInheritance key={row.key}
    row={{ key: row.key, title }} view={row.members[0]?.view ?? row.environment} global={row.environment} members={row.members}
    mixed={row.mixed} overrides={all ? row.overrides : []} all={all} disabled={blocked}
    onResetOverrides={(ids) => setReview({ reset: ids })}
    onOpenOverride={(id) => {
      const group = data.catalog.groups.find((entry) => entry.members.some((member) => member.project_id === id));
      if (group) scope?.select({ kind: "checkout", group_key: group.key, project_id: id });
    }} />;
  const hasOwnOverride = (row: NonNullable<(typeof rows)[number]>) =>
    row.mixed || (all && row.overrides.length > 0) || row.members.some((member) => member.view.source === "project");
  const primaryModelInheritance = !hasOwnOverride(modelRow) && hasOwnOverride(engineRow) ? engineRow : modelRow;
  const primaryTuningInheritance = !hasOwnOverride(effortRow) && hasOwnOverride(optionsRow) ? optionsRow : effortRow;
  const showModelInheritance = hasActiveInheritance(all, primaryModelInheritance.mixed, all ? primaryModelInheritance.overrides : []);
  const showTuningInheritance = (Boolean(selected.model) || hasOwnOverride(effortRow) || hasOwnOverride(optionsRow))
    && hasActiveInheritance(all, primaryTuningInheritance.mixed, all ? primaryTuningInheritance.overrides : []);
  const overrides = [...new Set(rows.flatMap((row) => row?.overrides.map((entry) => entry.project_id) ?? []))];
  const hasOverride = rows.some((row) => row?.members.some((member) => member.view.source === "project"));
  const showModelActions = showModelInheritance || (!all && hasOverride) || (all && overrides.length > 0);
  const affected = review === "inherit" ? [...new Set(rows.flatMap((row) =>
    row?.members.flatMap(({ project_id, view }) => project_id && view.source === "project" ? [project_id] : []) ?? []))]
    : review?.reset ?? [];
  return <SettingGroup>
    {review && <ModelResetReview result={data} ids={affected} disabled={blocked || !affected.length}
      onCancel={() => setReview(null)} onConfirm={() => { setReview(null); void commit(review); }} />}
    <SettingRow title="Default model" description={all ? "Default model for new threads. Projects can override it." : hasOverride ? "Overrides All projects" : "Default for new threads in this project."} actions={
      showModelActions ? <div className="setting-inheritance-actions">
        {showModelInheritance ? inheritance(primaryModelInheritance, "Default model") : null}
        {!all && hasOverride ? <NativeButton size="sm" variant="ghost" disabled={blocked} onClick={() => setReview("inherit")}>Inherit</NativeButton> : null}
        {all && overrides.length > 0 ? <NativeButton size="sm" variant="ghost" disabled={blocked}
          onClick={() => setReview({ reset: overrides })}>Reset all</NativeButton> : null}
      </div> : undefined
    }>
      <fieldset className="preference-control" disabled={blocked} aria-busy={saving || undefined}>
        {representative ? <ModelPickerTrigger engines={engines} selected={{ engine: representative.id, model: selected.model }} disabled={blocked}
          triggerLabel={triggerLabel} showUnmanaged={false}
          onPick={(choice) => { void commit({ engine: choice.engine, model: choice.model, effort: null, options: {} }); }} />
          : <span>No providers available</span>}
        {unmanagedDefault ? <>
          <UnmanagedLabel engine={unmanagedDefault} variant="status" />
          <StatusPill tone="idle" label={LABEL_TEXT.not_verified} />
        </> : null}
        {(selected.engine || selected.model || mixed) ? <NativeButton size="sm" variant="ghost" disabled={blocked}
          onClick={() => { void commit({ engine: "", model: null, effort: null, options: {} }); }}>Automatic</NativeButton> : null}
      </fieldset>
    </SettingRow>
    {unmanagedSentence ? <p className="setting-line-desc">{unmanagedSentence}</p> : null}
    <ModelTuning engine={representative?.id ?? null} selected={selected} mixed={tuningMixed} disabled={blocked}
      inheritance={showTuningInheritance ? inheritance(primaryTuningInheritance, "Effort and options") : null}
      onChange={(next) => { void commit(next); }} />
    {error || result.error ? <div className="field-error" role="alert">
      {error ?? result.error?.message}
      <NativeButton size="sm" disabled={saving || result.refreshing} onClick={() => {
        void result.reload().then(() => { if (mounted.current) setConflict(false); });
      }}>Reload</NativeButton>
      {draft ? <NativeButton size="sm" disabled={blocked} onClick={() => {
        if (draft === "inherit" || "reset" in draft) setReview(draft);
        else void commit(draft);
      }}>Retry</NativeButton> : null}
    </div> : null}
  </SettingGroup>;
}

/**
 * Effort and the other options the default model offers, each left to the model
 * ("Automatic") or set. They are saved with the model, so choosing another model
 * clears them.
 */
function ModelTuning({ engine, selected, mixed, disabled, inheritance, onChange }: {
  engine: string | null;
  selected: Required<DefaultModelChoice>;
  mixed: boolean;
  disabled: boolean;
  inheritance: React.ReactNode;
  onChange(choice: Required<DefaultModelChoice>): void;
}) {
  const catalog = useEngineModels(engine);
  const model = selected.model ? catalog?.models.find((entry) => entry.id === selected.model) ?? null : null;
  const choices = model?.options ?? [];
  const description = !selected.model ? "Choose a model to set its effort and options."
    : choices.length === 0 ? "This model offers no effort or options." : "Saved with the default model.";
  return <SettingRow title="Effort and options" description={description} actions={
    inheritance ? <div className="setting-inheritance-actions">{inheritance}</div> : undefined
  }>
    <fieldset className="preference-control model-tuning-controls" disabled={disabled || choices.length === 0}>
      {choices.map((option) => {
        const effort = option.id === "effort";
        const value = effort ? selected.effort ?? "" : selected.options[option.id] ?? "";
        return <div key={option.id} className="model-tuning-field">
          <span className="model-tuning-label">{option.label}</span>
          <NativeSelect ariaLabel={`Default ${option.label}`} disabled={disabled}
            value={mixed ? "__mixed__" : value}
            options={[
              ...(mixed ? [{ value: "__mixed__", label: "Mixed", disabled: true }] : []),
              { value: "", label: "Automatic" },
              ...option.values.map((entry) => ({ value: entry.id, label: entry.label })),
            ]}
            onChange={(next) => {
              const options = { ...selected.options };
              if (!effort) { if (next) options[option.id] = next; else delete options[option.id]; }
              onChange({ ...selected, effort: effort ? next || null : selected.effort, options });
            }} />
        </div>;
      })}
    </fieldset>
  </SettingRow>;
}

/** A select of the provider's known models plus None and Other…, which shows a field for a model id the service takes as free text. */
export function FallbackControl({ value, save, disabled, engine: engineId }: { value: string; save(next: string): void; disabled: boolean; engine?: string | null }) {
  const engines = useWorkspace((state) => state.engines.data) ?? [];
  const installed = engines.filter((entry) => entry.installed && !entry.instance_of);
  const wanted = engineId?.trim() ?? "";
  const engine = wanted ? installed.find((entry) => entry.id === wanted)?.id ?? null : installed[0]?.id ?? null;
  const models = useEngineModels(engine)?.models ?? [];
  const known = value === "" || models.some((model) => model.id === value);
  const [other, setOther] = useState(!known);
  const [draft, setDraft] = useState(value);
  const [touched, setTouched] = useState(false);
  useEffect(() => { setDraft(value); setOther(!known); }, [value, known]);
  const showOther = other || !known;
  return <div className="set-fallback">
    <NativeSelect ariaLabel="Fallback model" disabled={disabled} value={showOther ? "__other" : value}
      options={[
        { value: "", label: "None" },
        ...models.map((model) => ({ value: model.id, label: model.label })),
        { value: "__other", label: "Other…" },
      ]}
      onChange={(next) => {
        if (next === "__other") { setOther(true); setTouched(false); if (known) setDraft(""); return; }
        if (next === "") {
          setOther(false); setTouched(false); setDraft("");
          if (value !== "") save("");
          return;
        }
        setOther(false); setTouched(false); setDraft(next);
        save(next);
      }} />
    {showOther ? <label className="set-fallback-id"><span>Model id</span>
      <input aria-label="Model id" className="mono" spellCheck={false} disabled={disabled} value={draft}
        onChange={(event) => { setTouched(true); setDraft(event.target.value); }}
        onBlur={() => { if (touched && draft.trim() !== value) save(draft.trim()); }}
        onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); event.currentTarget.blur(); } }} /></label> : null}
  </div>;
}

/** The model a turn runs on when its own has left the provider's list; empty means none. */
export function FallbackModel({ disabled = false }: { disabled?: boolean }) {
  const scope = useSettingsScope();
  const query = scope?.active ? scope.query : {};
  const preferencesRevision = useUi((state) => state.preferencesRevision);
  const defaults = useAsync(`fallback-default-engine:${preferencesRevision}:${JSON.stringify(query)}`,
    (signal) => queryPreferences({ scope: query, keys: ["default_engine"] }, signal), { keep: true });
  const engineRow = defaults.data?.rows.find((row) => row.key === "default_engine");
  const defaultEngine = typeof engineRow?.value === "string" ? engineRow.value : null;
  return <fieldset className="preference-control" disabled={disabled}>
    <PreferenceGroups groups={[{ title: "", rows: [{ key: "fallback_model", title: "Fallback model", inheritance: true,
      description: "Used when the default model is unavailable",
      render: (value, save, control) => <FallbackControl value={typeof value === "string" ? value : ""} save={save} disabled={control.disabled} engine={defaultEngine} /> }] }]} />
  </fieldset>;
}
