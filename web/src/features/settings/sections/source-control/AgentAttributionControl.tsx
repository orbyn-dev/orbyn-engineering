import { useEffect, useRef, useState } from "react";
import type { PreferenceEdit } from "../../../../generated/PreferenceEdit";
import type { ProjectScopesQuery } from "../../../../generated/ProjectScopesQuery";
import type { ScopedPreferenceRow } from "../../../../generated/ScopedPreferenceRow";
import { toFailure, useAsync } from "../../../../lib/useAsync";
import { useUi } from "../../../../product/state/ui";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { NativeButton, NativeSelect } from "../../../../ui/native";
import { queryPreferences, updatePreferences } from "../../api";
import { hasActiveInheritance, PreferenceInheritance, preferenceSource } from "../../rows/PreferenceInheritance";
import { SettingGroup, SettingRow } from "../../rows/SettingRow";
import { useSettingsScope } from "../../rows/SettingsScopeContext";
import { settingsLabel } from "../../settingsSearch";

const COAUTHOR_KEY = "orbyn_coauthor_attribution";
const STRIP_KEY = "remove_agent_credits_on_merge";
const KEYS = [COAUTHOR_KEY, STRIP_KEY] as const;

export type AttributionMode = "include" | "strip_on_merge" | "none";

export function attributionModeOf(coauthor: unknown, stripOnMerge: unknown): AttributionMode {
  if (coauthor === false) return "none";
  return stripOnMerge === true ? "strip_on_merge" : "include";
}

const MODE_LABELS: Record<AttributionMode, string> = {
  include: "Include in commits & PRs",
  strip_on_merge: "Include while working, strip on merge",
  none: "Off",
};

const MODE_DESCRIPTIONS: Record<AttributionMode | "mixed", string> = {
  include: "Include Orbyn co-author attribution in commits, pull requests, and merged commits.",
  strip_on_merge: "Include co-author attribution while working, and strip agent credit lines when merging PRs.",
  none: "Do not add co-author trailers, and strip agent credit lines when merging PRs.",
  mixed: "Projects in this scope use different attribution policies.",
};

function editsForMode(mode: AttributionMode): Record<string, PreferenceEdit> {
  if (mode === "include") {
    return { [COAUTHOR_KEY]: { op: "set", value: true }, [STRIP_KEY]: { op: "set", value: false } };
  }
  if (mode === "strip_on_merge") {
    return { [COAUTHOR_KEY]: { op: "set", value: true }, [STRIP_KEY]: { op: "set", value: true } };
  }
  return { [COAUTHOR_KEY]: { op: "set", value: false }, [STRIP_KEY]: { op: "set", value: true } };
}

type FailedEdit = {
  message: string;
  edits: Record<string, PreferenceEdit>;
  canRetry: boolean;
  revisions: Record<string, string>;
  membership: string;
};

/**
 * Unified Agent attribution reconciling `orbyn_coauthor_attribution` and `remove_agent_credits_on_merge`
 * with standard scoped inheritance. Kept in its own read so older services rejecting attribution
 * leave other Git settings usable and retry only attribution.
 */
export function AgentAttributionControl() {
  const scope = useSettingsScope();
  const query = scope?.active ? scope.query : {};
  return <ScopedAttribution key={JSON.stringify(query)} query={query} />;
}

function ScopedAttribution({ query }: { query: ProjectScopesQuery }) {
  const scope = useSettingsScope();
  const showInheritance = scope?.inheritance ?? false;
  const list = useAsync(JSON.stringify([query, KEYS]), (signal) =>
    queryPreferences({ scope: query, keys: [...KEYS] }, signal), { keep: true });
  const [feedback, setFeedback] = useState<"saving" | "saved" | null>(null);
  const [failure, setFailure] = useState<FailedEdit | null>(null);
  const pending = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useEffect(() => {
    if (feedback !== "saved") return;
    const timer = window.setTimeout(() => setFeedback(null), 2500);
    return () => window.clearTimeout(timer);
  }, [feedback]);

  if (list.status === "loading") return <Loading label="Loading settings" rows={1} />;
  if (list.status === "error") return <ErrorState title="Couldn't load settings" failure={list.error} onRetry={list.reload} />;

  const result = list.data;
  const coauthorRow = result.rows.find((entry) => entry.key === COAUTHOR_KEY);
  const stripRow = result.rows.find((entry) => entry.key === STRIP_KEY);
  if (!coauthorRow && !stripRow) return null;

  const activeRows = [coauthorRow, stripRow].filter((entry): entry is ScopedPreferenceRow => Boolean(entry));
  const primaryRow = coauthorRow ?? stripRow!;
  const all = result.catalog.selection.kind === "all_projects";
  const projectScoped = activeRows.every((entry) => entry.project_scoped);
  const disabled = feedback === "saving" || list.refreshing || result.catalog.selection.kind === "unavailable" || (!all && !projectScoped);

  const revisions: Record<string, string> = Object.fromEntries(activeRows.map((entry) => [entry.key, entry.revision]));
  const save = (edits: Record<string, PreferenceEdit>) => {
    const filteredEdits = Object.fromEntries(Object.entries(edits).filter(([key]) => key in revisions));
    if (pending.current || disabled || Object.keys(filteredEdits).length === 0) return;
    pending.current = true;
    setFeedback("saving");
    void updatePreferences({
      scope: query,
      membership_version: result.catalog.version,
      if_match: Object.fromEntries(Object.keys(filteredEdits).map((key) => [key, revisions[key]!])),
      edits: filteredEdits,
    }).then(() => {
      useUi.getState().bumpPreferencesRevision();
      if (mounted.current) {
        setFailure(null);
        setFeedback("saved");
        list.reload();
      }
    }).catch((cause) => {
      const { message, status } = toFailure(cause);
      if (mounted.current) {
        setFeedback(null);
        setFailure({
          message,
          edits: filteredEdits,
          revisions,
          membership: result.catalog.version,
          canRetry: status !== 409,
        });
      }
    }).finally(() => {
      pending.current = false;
    });
  };

  const title = settingsLabel("source-control-coauthor-attribution");
  const mixed = Boolean(coauthorRow?.mixed || stripRow?.mixed);
  const hasOverride = activeRows.some((entry) => entry.members.some((member) => member.view.source === "project"));
  const hasGlobal = activeRows.some((entry) => entry.environment.source === "global");
  const overrideMap = new Map<string, (typeof primaryRow.overrides)[number]>();
  for (const entry of activeRows) {
    for (const ov of entry.overrides) {
      if (!overrideMap.has(ov.project_id)) overrideMap.set(ov.project_id, ov);
    }
  }
  const overrides = [...overrideMap.values()];
  const provenance = showInheritance && projectScoped;
  const showProvenance = provenance && hasActiveInheritance(all, mixed, overrides);
  const effectiveView = hasOverride
    ? (activeRows.flatMap((entry) => entry.members).find((member) => member.view.source === "project")?.view ?? primaryRow.environment)
    : (primaryRow.members[0]?.view ?? primaryRow.environment);
  const source = showProvenance ? preferenceSource(effectiveView, mixed, primaryRow.members)
    : showInheritance && !projectScoped ? "Applies to this device" : undefined;

  const showInheritButton = !all && hasOverride;
  const showResetButton = all && hasGlobal;
  const inheritAll = () => save(Object.fromEntries(activeRows.map((entry) => [entry.key, { op: "inherit" }])));
  const resetOverrides = (ids: string[]) => save(Object.fromEntries(activeRows.map((entry) => [entry.key, { op: "reset_overrides", project_ids: ids }])));

  const shownFailure = feedback ? undefined : failure;
  const revisionsMatch = shownFailure && Object.entries(revisions).every(([key, rev]) => shownFailure.revisions[key] === rev);
  const retry = shownFailure?.canRetry && revisionsMatch && shownFailure.membership === result.catalog.version ? shownFailure.edits : undefined;

  const displayedCoauthor = shownFailure?.edits[COAUTHOR_KEY]?.op === "set" ? shownFailure.edits[COAUTHOR_KEY].value : (coauthorRow?.value ?? true);
  const displayedStrip = shownFailure?.edits[STRIP_KEY]?.op === "set" ? shownFailure.edits[STRIP_KEY].value : (stripRow?.value ?? false);
  const displayedMixed = shownFailure ? false : mixed;
  const mode = attributionModeOf(displayedCoauthor, displayedStrip);

  const actions = showProvenance || showInheritButton || showResetButton ? (
    <div className="setting-inheritance-actions">
      {showProvenance ? (
        <PreferenceInheritance
          row={{ key: COAUTHOR_KEY, title }}
          view={{ ...effectiveView, value: MODE_LABELS[mode] }}
          global={{
            ...primaryRow.environment,
            value: MODE_LABELS[attributionModeOf(coauthorRow?.environment.value ?? true, stripRow?.environment.value ?? false)],
          }}
          members={primaryRow.members}
          mixed={mixed}
          overrides={all ? overrides : []}
          all={all}
          disabled={disabled}
          onResetOverrides={resetOverrides}
          onOpenOverride={(id) => {
            const group = result.catalog.groups.find((entry) => entry.members.some((member) => member.project_id === id));
            if (group) scope?.select({ kind: "checkout", group_key: group.key, project_id: id });
          }}
        />
      ) : null}
      {showInheritButton ? (
        <NativeButton size="sm" variant="ghost" disabled={disabled} aria-label={`Use inherited value for ${title}`} title="Reset to inherited value"
          onClick={inheritAll}>Use inherited value</NativeButton>
      ) : null}
      {showResetButton ? (
        <NativeButton size="sm" variant="ghost" disabled={disabled} aria-label={`Reset ${title} to default`}
          onClick={inheritAll}>Reset</NativeButton>
      ) : null}
    </div>
  ) : undefined;

  const options = [
    ...(displayedMixed ? [{ value: "mixed", label: "Mixed", disabled: true }] : []),
    { value: "include", label: MODE_LABELS.include },
    { value: "strip_on_merge", label: MODE_LABELS.strip_on_merge },
    { value: "none", label: MODE_LABELS.none },
  ];

  return (
    <SettingGroup>
      <SettingRow
        title={title}
        description={MODE_DESCRIPTIONS[displayedMixed ? "mixed" : mode]}
        note={source}
        tag={feedback && !shownFailure ? <span role="status" className="setting-line-desc">{feedback === "saving" ? "Saving…" : "Saved"}</span> : null}
        error={shownFailure && (
          <>
            {shownFailure.message}{" "}
            {retry
              ? <NativeButton size="sm" variant="ghost" disabled={disabled} onClick={() => save(retry)}>Retry</NativeButton>
              : <NativeButton size="sm" variant="ghost" disabled={list.refreshing} onClick={() => { setFailure(null); list.reload(); }}>Reload</NativeButton>}
          </>
        )}
        actions={actions}
      >
        <NativeSelect
          ariaLabel={title}
          value={displayedMixed ? "mixed" : mode}
          disabled={disabled}
          options={options}
          onChange={(next) => save(editsForMode(next as AttributionMode))}
        />
      </SettingRow>
    </SettingGroup>
  );
}
