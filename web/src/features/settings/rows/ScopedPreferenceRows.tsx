import { useEffect, useRef, useState } from "react";
import { queryPreferences, updatePreferences } from "../api";
import type { JsonValue } from "../../../api/types";
import type { ProjectScopesQuery } from "../../../generated/ProjectScopesQuery";
import type { ScopedPreferenceRow } from "../../../generated/ScopedPreferenceRow";
import type { ScopedPreferencesResult } from "../../../generated/ScopedPreferencesResult";
import type { PreferenceEdit } from "../../../generated/PreferenceEdit";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { ErrorState, Loading } from "../../../product/ui/states";
import { SettingGroup, SettingRow } from "./SettingRow";
import { NativeButton, NativeSelect, ToggleSwitch } from "../../../ui/native";
import { hasActiveInheritance, PreferenceInheritance, preferenceSource } from "./PreferenceInheritance";
import type { PreferenceRow, PreferenceControl, PreferenceSaveResult } from "./preferenceTypes";
import { Segmented } from "../../../ui/Segmented";
import { useSettingsScope } from "./SettingsScopeContext";
import { runHandlers } from "../../../product/shell/shortcuts";
import { useUi } from "../../../product/state/ui";

type FailedEdit = {
  message: string;
  edit: PreferenceEdit;
  canRetry: boolean;
  revision: string;
  membership: string;
};

function mergePreferenceUpdate(
  current: ScopedPreferencesResult,
  changed: ScopedPreferencesResult | null | undefined,
  editedKey: string,
): ScopedPreferencesResult | null {
  if (!changed || !changed.catalog || !Array.isArray(changed.rows)) return null;
  const updates = new Map(changed.rows.map((entry) => [entry.key, entry]));
  if (!updates.has(editedKey)) return null;
  return {
    catalog: changed.catalog,
    rows: current.rows.map((entry) => updates.get(entry.key) ?? entry),
  };
}

/** Read and mutation identities stay attached to the scope that produced them. */
export function ScopedRows({ groups, query, inheritance }: {
  groups: { title: string; rows: PreferenceRow[] }[];
  query: ProjectScopesQuery;
  /** Shows where each value comes from; defaults to the pages that are project-scoped. */
  inheritance?: boolean;
}) {
  const scope = useSettingsScope();
  const showInheritance = inheritance ?? scope?.inheritance ?? false;
  const keys = groups.flatMap((group) => group.rows.map((row) => row.key));
  const scopeKey = JSON.stringify([query, keys]);
  const list = useAsync(scopeKey, (signal) =>
    queryPreferences({ scope: query, keys }, signal), { keep: true });
  const [feedback, setFeedback] = useState<{ key: string; state: "saving" | "saved" } | null>(null);
  const [failures, setFailures] = useState<ReadonlyMap<string, FailedEdit>>(() => new Map());
  const [resetGen, setResetGen] = useState<ReadonlyMap<string, number>>(() => new Map());
  const bumpReset = (key: string) => setResetGen((current) => {
    const next = new Map(current);
    next.set(key, (current.get(key) ?? 0) + 1);
    return next;
  });
  const clearFailure = (key: string) => setFailures((current) => {
    if (!current.has(key)) return current;
    const next = new Map(current);
    next.delete(key);
    return next;
  });
  const busy = feedback?.state === "saving";
  useEffect(() => {
    if (feedback?.state !== "saved") return;
    const timer = window.setTimeout(() => setFeedback(null), 2500);
    return () => window.clearTimeout(timer);
  }, [feedback]);
  const pending = useRef(false);
  const mounted = useRef(true);
  const fieldsetRefs = useRef<Map<string, HTMLFieldSetElement>>(new Map());
  const pendingRowFocus = useRef<{ key: string; kind: "inherit" | "reset" | "error" } | null>(null);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useEffect(() => { pendingRowFocus.current = null; }, [scopeKey]);
  useEffect(() => {
    const req = pendingRowFocus.current;
    if (!req) return;
    if (list.status === "error") { pendingRowFocus.current = null; return; }
    if (list.status !== "ready" || busy || list.refreshing) return;
    const row = list.data.rows.find((entry) => entry.key === req.key);
    const isAll = list.data.catalog.selection.kind === "all_projects";
    const stillVisible = req.kind === "inherit"
      ? !isAll && Boolean(row?.members.some((member) => member.view.source === "project"))
      : req.kind === "reset"
        ? isAll && row?.environment.source === "global"
        : failures.has(req.key);
    if (stillVisible) return;
    pendingRowFocus.current = null;
    const active = document.activeElement;
    if (active !== null && active !== document.body && active !== document.documentElement) return;
    const fieldset = fieldsetRefs.current.get(req.key);
    if (!fieldset || fieldset.disabled) return;
    const target = fieldset.querySelector<HTMLElement>(
      'button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])',
    );
    target?.focus({ preventScroll: true });
  }, [list.status, list.data, list.refreshing, busy, failures]);
  if (list.status === "loading") return <Loading label="Loading settings" rows={3} />;
  if (list.status === "error") return <ErrorState title="Couldn't load settings" failure={list.error} onRetry={list.reload} />;
  const result = list.data;
  const all = result.catalog.selection.kind === "all_projects";
  const disabled = busy || list.refreshing || result.catalog.selection.kind === "unavailable";
  const commit = async (row: ScopedPreferenceRow, edit: PreferenceEdit): Promise<PreferenceSaveResult> => {
    if (pending.current || disabled) return { saved: false, error: null };
    pending.current = true;
    setFeedback({ key: row.key, state: "saving" });
    try {
      const changed = await updatePreferences({
        scope: query, membership_version: result.catalog.version,
        if_match: { [row.key]: row.revision }, edits: { [row.key]: edit },
      });
      useUi.getState().bumpPreferencesRevision();
      const merged = mergePreferenceUpdate(result, changed, row.key);
      if (mounted.current) {
        clearFailure(row.key);
        setFeedback({ key: row.key, state: "saved" });
        if (edit.op === "inherit") bumpReset(row.key);
        if (merged) list.setData(merged);
        else list.reload();
      }
      if (row.key === "default_project_scripts") runHandlers("projectActions.reload");
      if (row.key === "quit_confirmation") runHandlers("quitConfirmation.reload");
      return {
        saved: true,
        row: merged
          ? merged.rows.find((value) => value.key === row.key)
          : Array.isArray(changed?.rows)
            ? changed.rows.find((value) => value.key === row.key)
            : undefined,
      };
    } catch (failure) {
      const { message, status } = toFailure(failure);
      // A conflict needs fresh data. Action dialogs own their own drafts and confirmations.
      if (mounted.current) {
        if (pendingRowFocus.current?.key === row.key) pendingRowFocus.current = null;
        setFeedback(null);
        setFailures((current) => new Map(current).set(row.key, {
          message, edit, revision: row.revision, membership: result.catalog.version,
          canRetry: status !== 409 && row.key !== "default_project_scripts",
        }));
      }
      return { saved: false, error: message };
    } finally {
      pending.current = false;
    }
  };
  const save = (row: ScopedPreferenceRow, edit: PreferenceEdit) => { void commit(row, edit); };
  return <>
    {groups.filter((group) => group.rows.some((row) => result.rows.some((entry) => entry.key === row.key))).map((group) => <SettingGroup key={group.title} title={group.title}>
      {group.rows.map((row) => {
        const value = result.rows.find((entry) => entry.key === row.key);
        if (!value) return null;
        const rowOf = (key: string) => result.rows.find((entry) => entry.key === key);
        const valueOf = (key: string) => rowOf(key)?.value;
        if (row.showWhen && !row.showWhen(valueOf)) return null;
        const rowDisabled = row.disabledWhen ? row.disabledWhen(rowOf) : false;
        const hasOverride = value.members.some((member) => member.view.source === "project");
        const description = row.describe?.(valueOf) ?? row.description;
        const status = feedback?.key === row.key ? feedback : null;
        const draft = failures.get(row.key);
        const failure = status ? undefined : draft;
        const displayed = draft?.edit.op === "set" ? { ...value, mixed: false, value: draft.edit.value } : value;
        const retry = failure?.canRetry && failure.revision === value.revision && failure.membership === result.catalog.version ? failure.edit : undefined;
        const provenance = showInheritance && (inheritance === true || value.project_scoped);
        const showProvenance = provenance && hasActiveInheritance(all, value.mixed, value.overrides);
        const source = showProvenance ? preferenceSource(value.members[0]?.view ?? value.environment, value.mixed, value.members)
          : showInheritance && !value.project_scoped ? "Applies to this device" : undefined;
        const showInheritButton = !all && hasOverride;
        const showResetButton = all && value.environment.source === "global";
        const actions = showProvenance || showInheritButton || showResetButton ? (
          <div className="setting-inheritance-actions">
            {showProvenance ? <PreferenceInheritance row={row} view={value.members[0]?.view ?? value.environment} global={value.environment}
              members={value.members} mixed={value.mixed} overrides={all ? value.overrides : []} all={all} disabled={disabled}
              onResetOverrides={(ids) => save(value, { op: "reset_overrides", project_ids: ids })}
              onOpenOverride={(id) => {
                const group = result.catalog.groups.find((entry) => entry.members.some((member) => member.project_id === id));
                if (group) scope?.select({ kind: "checkout", group_key: group.key, project_id: id });
              }} /> : null}
            {showInheritButton ? <NativeButton size="sm" variant="ghost" disabled={disabled}
              aria-label={`Use inherited value for ${row.title}`} title="Reset to inherited value" onClick={(event) => {
                if (event.currentTarget.contains(document.activeElement)) pendingRowFocus.current = { key: row.key, kind: "inherit" };
                save(value, { op: "inherit" });
              }}>Use inherited value</NativeButton> : null}
            {showResetButton ? <NativeButton size="sm" variant="ghost" disabled={disabled}
              aria-label={`Reset ${row.title} to default`} onClick={(event) => {
                if (event.currentTarget.contains(document.activeElement)) pendingRowFocus.current = { key: row.key, kind: "reset" };
                save(value, { op: "inherit" });
              }}>Reset</NativeButton> : null}
          </div>
        ) : undefined;
        const controlDisabled = disabled || rowDisabled || (!all && !value.project_scoped);
        return <SettingRow key={row.key} title={row.title} description={description} stacked={row.stacked}
          note={source}
          muted={rowDisabled}
          tag={status && !failure ? <span role="status" className="setting-line-desc">{status.state === "saving" ? "Saving…" : "Saved"}</span> : null}
          error={failure && <>{failure.message} {retry
            ? <NativeButton size="sm" variant="ghost" disabled={disabled} onClick={(event) => {
              if (event.currentTarget.contains(document.activeElement)) pendingRowFocus.current = { key: row.key, kind: "error" };
              save(value, retry);
            }}>Retry</NativeButton>
            : <NativeButton size="sm" variant="ghost" disabled={list.refreshing} onClick={(event) => {
              if (event.currentTarget.contains(document.activeElement)) pendingRowFocus.current = { key: row.key, kind: "error" };
              clearFailure(row.key); bumpReset(row.key); list.reload();
            }}>Reload</NativeButton>}</>}
          actions={actions}>
          <fieldset ref={(el) => { if (el) fieldsetRefs.current.set(row.key, el); else fieldsetRefs.current.delete(row.key); }} className="preference-control" disabled={controlDisabled} aria-busy={status?.state === "saving" || undefined}>
            <ValueControl key={`${row.key}:${resetGen.get(row.key) ?? 0}`} row={row} value={displayed} control={{ disabled: controlDisabled, mixed: displayed.mixed, all, hasOverride, commit: (edit) => commit(value, edit) }} save={(next) => save(value, { op: "set", value: next as JsonValue })} />
          </fieldset>

        </SettingRow>;
      })}
    </SettingGroup>)}
  </>;
}

function ValueControl({ row, value, save, control }: { row: PreferenceRow; value: ScopedPreferenceRow; control: PreferenceControl; save(value: unknown): void }) {
  if (row.render) return <div>
    {value.mixed && !row.handlesMixed ? <span>Mixed</span> : null}
    {row.render(value.value, save, control)}
  </div>;
  if (row.options && row.segmented && !value.mixed) return <Segmented label={row.title} value={row.shown ? row.shown(value.value) : String(value.value ?? "")} options={row.options}
    onChange={(next) => save(row.parse ? row.parse(next) : next)} />;
  if (row.options) {
    const selected = value.mixed ? "__mixed__" : row.shown ? row.shown(value.value) : String(value.value ?? "");
    // A stored value the options do not offer (a custom model, or one from a list that is loading) still shows, and changes nothing until picked.
    const baseOptions = value.mixed || row.options.some((option) => option.value === selected)
      ? row.options
      : [...row.options, { value: selected, label: selected }];
    const selectOptions = [
      ...(value.mixed ? [{ value: "__mixed__", label: "Mixed", disabled: true }] : []),
      ...baseOptions.map((option) => ({ value: option.value, label: option.label, disabled: option.disabled })),
    ];
    return <NativeSelect ariaLabel={row.title} value={selected} disabled={control.disabled} options={selectOptions}
      onChange={(next) => save(row.parse ? row.parse(next) : next)} />;
  }
  if (typeof value.default === "boolean") {
    return value.mixed ? (
      <button
        type="button"
        role="switch"
        aria-label={row.title}
        aria-checked="mixed"
        disabled={control.disabled}
        className="native-toggle-track"
        data-checked="mixed"
        onClick={() => save(true)}
      >
        <span className="native-toggle-thumb" aria-hidden="true" />
      </button>
    ) : (
      <ToggleSwitch
        checked={value.value === true}
        disabled={control.disabled}
        onChange={save}
        label={row.title}
        hideLabel
      />
    );
  }
  return <TextValueControl row={row} value={value} save={save} />;
}

function TextValueControl({ row, value, save }: { row: PreferenceRow; value: ScopedPreferenceRow; save(value: unknown): void }) {
  const stored = value.mixed ? "" : String(value.value ?? "");
  const [draft, setDraft] = useState(stored);
  const touched = useRef(false);
  const focused = useRef(false);
  useEffect(() => {
    if (focused.current && touched.current) return;
    setDraft(stored);
    touched.current = false;
  }, [stored, value.revision]);
  const props = {
    "aria-label": row.title,
    placeholder: value.mixed ? "Mixed" : row.placeholder,
    value: draft,
    onFocus: () => {
      focused.current = true;
    },
    onChange: (event: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      touched.current = true;
      setDraft(event.target.value);
    },
    onBlur: () => {
      focused.current = false;
      if (!touched.current) return;
      touched.current = false;
      const next = row.parse ? row.parse(draft) : typeof value.default === "number" ? Number(draft) : draft;
      if (value.mixed || !Object.is(next, value.value)) save(next);
    },
  };
  return row.multiline ? <textarea {...props} rows={2} /> : <input {...props} type={typeof value.default === "number" ? "number" : "text"} />;
}
