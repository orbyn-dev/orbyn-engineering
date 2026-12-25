import { type ReactNode, useEffect, useRef, useState } from "react";
import type { JsonValue } from "../../../api/types";
import type { PreferenceEdit } from "../../../generated/PreferenceEdit";
import type { ProjectScopesQuery } from "../../../generated/ProjectScopesQuery";
import type { ScopedPreferenceRow } from "../../../generated/ScopedPreferenceRow";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { ErrorState, Loading } from "../../../product/ui/states";
import { NativeButton, NativeSelect, ToggleSwitch } from "../../../ui/native";
import { queryPreferences, updatePreferences } from "../api";
import { hasActiveInheritance, PreferenceInheritance, preferenceSource } from "../rows/PreferenceInheritance";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { settingsLabel } from "../settingsSearch";

interface WritingStyle {
  mode: "repo_conventions" | "conventional_commits" | "custom";
  custom_instructions: string;
  follow_templates: boolean;
}

const KEY = "source_control_writing_style";

export function WritingStyleControl({
  value,
  save,
  mixed = false,
  disabled = false,
  note,
  tag,
  error,
  actions,
}: {
  value: unknown;
  save(value: WritingStyle): void;
  mixed?: boolean;
  disabled?: boolean;
  note?: ReactNode;
  tag?: ReactNode;
  error?: ReactNode;
  actions?: ReactNode;
}) {
  const stored = (value && typeof value === "object" ? value : {}) as Partial<WritingStyle>;
  const [style, setStyle] = useState<WritingStyle>({
    mode: stored.mode ?? "repo_conventions",
    custom_instructions: stored.custom_instructions ?? "",
    follow_templates: stored.follow_templates ?? true,
  });
  const change = (next: WritingStyle) => { setStyle(next); save(next); };
  const options = [
    ...(mixed ? [{ value: "mixed", label: "Mixed", disabled: true }] : []),
    { value: "repo_conventions", label: "Repository conventions" },
    { value: "conventional_commits", label: "Conventional Commits" },
    { value: "custom", label: "Custom instructions" },
  ];
  return (
    <>
      <SettingRow
        title={settingsLabel("source-control-writing-style")}
        description="How generated commit messages read"
        note={note}
        tag={tag}
        error={error}
        actions={actions}
      >
        <div className="sc-writing">
          <NativeSelect
            ariaLabel="Source control writing style"
            value={mixed ? "mixed" : style.mode}
            disabled={disabled}
            options={options}
            onChange={(next) => change({ ...style, mode: next as WritingStyle["mode"] })}
          />
          {style.mode === "custom" && !mixed ? (
            <textarea
              aria-label="Custom source control writing instructions"
              rows={3}
              maxLength={8000}
              disabled={disabled}
              value={style.custom_instructions}
              onChange={(event) => setStyle({ ...style, custom_instructions: event.target.value })}
              onBlur={() => save(style)}
            />
          ) : null}
        </div>
      </SettingRow>
      <SettingRow
        title={settingsLabel("source-control-pr-templates")}
        description="Fill pull request or merge request templates from the repository when present"
      >
        {mixed ? (
          <button
            type="button"
            role="switch"
            aria-label={settingsLabel("source-control-pr-templates")}
            aria-checked="mixed"
            disabled={disabled}
            className="native-toggle-track"
            data-checked="mixed"
            onClick={() => change({ ...style, follow_templates: true })}
          >
            <span className="native-toggle-thumb" aria-hidden="true" />
          </button>
        ) : (
          <ToggleSwitch
            checked={style.follow_templates}
            disabled={disabled}
            onChange={(checked) => change({ ...style, follow_templates: checked })}
            label={settingsLabel("source-control-pr-templates")}
            hideLabel
          />
        )}
      </SettingRow>
    </>
  );
}

export type ScopedPreferenceFailure<TMeta> = TMeta & {
  message: string;
  canRetry: boolean;
  membership: string;
};

/** Shared save/feedback/error-handling lifecycle for scoped preference controls. */
export function useScopedPreferenceSave<TMeta>(
  query: ProjectScopesQuery,
  reload: () => void,
) {
  const [feedback, setFeedback] = useState<"saving" | "saved" | null>(null);
  const [failure, setFailure] = useState<ScopedPreferenceFailure<TMeta> | null>(null);
  const pending = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useEffect(() => {
    if (feedback !== "saved") return;
    const timer = window.setTimeout(() => setFeedback(null), 2500);
    return () => window.clearTimeout(timer);
  }, [feedback]);

  const submit = (
    disabled: boolean,
    membership: string,
    ifMatch: Record<string, string>,
    edits: Record<string, PreferenceEdit>,
    meta: TMeta,
  ) => {
    if (pending.current || disabled || Object.keys(edits).length === 0) return;
    pending.current = true;
    setFeedback("saving");
    void updatePreferences({
      scope: query,
      membership_version: membership,
      if_match: ifMatch,
      edits,
    }).then(() => {
      useUi.getState().bumpPreferencesRevision();
      if (mounted.current) {
        setFailure(null);
        setFeedback("saved");
        reload();
      }
    }).catch((cause) => {
      const { message, status } = toFailure(cause);
      if (mounted.current) {
        setFeedback(null);
        setFailure({ ...meta, message, membership, canRetry: status !== 409 });
      }
    }).finally(() => {
      pending.current = false;
    });
  };

  return { feedback, failure, clearFailure: () => setFailure(null), submit };
}

export function SourceControlWriting() {
  const scope = useSettingsScope();
  const query = scope?.active ? scope.query : {};
  return <ScopedWritingStyle key={JSON.stringify(query)} query={query} />;
}

function ScopedWritingStyle({ query }: { query: ProjectScopesQuery }) {
  const scope = useSettingsScope();
  const showInheritance = scope?.inheritance ?? false;
  const list = useAsync(JSON.stringify([query, [KEY]]), (signal) =>
    queryPreferences({ scope: query, keys: [KEY] }, signal), { keep: true });
  const { feedback, failure, clearFailure, submit } = useScopedPreferenceSave<{ edit: PreferenceEdit; revision: string }>(query, list.reload);
  if (list.status === "loading") return <Loading label="Loading settings" rows={2} />;
  if (list.status === "error") return <ErrorState title="Couldn't load settings" failure={list.error} onRetry={list.reload} />;
  const result = list.data;
  const row = result.rows.find((entry) => entry.key === KEY);
  if (!row) return null;
  const all = result.catalog.selection.kind === "all_projects";
  const disabled = feedback === "saving" || list.refreshing || result.catalog.selection.kind === "unavailable" || (!all && !row.project_scoped);
  const save = (target: ScopedPreferenceRow, edit: PreferenceEdit) => {
    submit(disabled, result.catalog.version, { [KEY]: target.revision }, { [KEY]: edit }, { edit, revision: target.revision });
  };
  const title = settingsLabel("source-control-writing-style");
  const hasOverride = row.members.some((member) => member.view.source === "project");
  const provenance = showInheritance && row.project_scoped;
  const showProvenance = provenance && hasActiveInheritance(all, row.mixed, row.overrides);
  const source = showProvenance ? preferenceSource(row.members[0]?.view ?? row.environment, row.mixed, row.members)
    : showInheritance && !row.project_scoped ? "Applies to this device" : undefined;
  const showInheritButton = !all && hasOverride;
  const showResetButton = all && row.environment.source === "global";
  const actions = showProvenance || showInheritButton || showResetButton ? (
    <div className="setting-inheritance-actions">
      {showProvenance ? (
        <PreferenceInheritance
          row={{ key: KEY, title }}
          view={row.members[0]?.view ?? row.environment}
          global={row.environment}
          members={row.members}
          mixed={row.mixed}
          overrides={all ? row.overrides : []}
          all={all}
          disabled={disabled}
          onResetOverrides={(ids) => save(row, { op: "reset_overrides", project_ids: ids })}
          onOpenOverride={(id) => {
            const group = result.catalog.groups.find((entry) => entry.members.some((member) => member.project_id === id));
            if (group) scope?.select({ kind: "checkout", group_key: group.key, project_id: id });
          }}
        />
      ) : null}
      {showInheritButton ? (
        <NativeButton size="sm" variant="ghost" disabled={disabled} aria-label={`Use inherited value for ${title}`} title="Reset to inherited value"
          onClick={() => save(row, { op: "inherit" })}>Use inherited value</NativeButton>
      ) : null}
      {showResetButton ? (
        <NativeButton size="sm" variant="ghost" disabled={disabled} aria-label={`Reset ${title} to default`}
          onClick={() => save(row, { op: "inherit" })}>Reset</NativeButton>
      ) : null}
    </div>
  ) : undefined;
  const shownFailure = feedback ? undefined : failure;
  const retry = shownFailure?.canRetry && shownFailure.revision === row.revision && shownFailure.membership === result.catalog.version ? shownFailure.edit : undefined;
  const displayed = shownFailure?.edit.op === "set" ? { value: shownFailure.edit.value, mixed: false } : { value: row.value, mixed: row.mixed };
  return (
    <SettingGroup>
      <WritingStyleControl
        key={row.revision}
        value={displayed.value}
        mixed={displayed.mixed}
        disabled={disabled}
        note={source}
        tag={feedback && !shownFailure ? <span role="status" className="setting-line-desc">{feedback === "saving" ? "Saving…" : "Saved"}</span> : null}
        error={shownFailure && (
          <>
            {shownFailure.message}{" "}
            {retry
              ? <NativeButton size="sm" variant="ghost" disabled={disabled} onClick={() => save(row, retry)}>Retry</NativeButton>
              : <NativeButton size="sm" variant="ghost" disabled={list.refreshing} onClick={() => { clearFailure(); list.reload(); }}>Reload</NativeButton>}
          </>
        )}
        actions={actions}
        save={(next) => save(row, { op: "set", value: next as unknown as JsonValue })}
      />
    </SettingGroup>
  );
}
