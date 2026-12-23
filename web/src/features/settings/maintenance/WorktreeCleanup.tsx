import { Fragment, useEffect, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import { api, queryPreferences, updatePreferences } from "../api";
import type { JsonValue } from "../../../api/types";
import type { PreferenceEdit } from "../../../generated/PreferenceEdit";
import type { ProjectScopeGroup } from "../../../generated/ProjectScopeGroup";
import type { ProjectScopesQuery } from "../../../generated/ProjectScopesQuery";
import type { ScopedPreferenceRow } from "../../../generated/ScopedPreferenceRow";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { NativeButton, NativeSelect } from "../../../ui/native";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { ErrorState, Loading } from "../../../product/ui/states";
import { PreferenceInheritance } from "../rows/PreferenceInheritance";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { useUi } from "../../../product/state/ui";

/** Turning cleanup on without a number of days uses this one. */
const DEFAULT_DAYS = 7;
const TITLE = "Automatic worktree cleanup";

/**
 * The days a worktree stays when cleanup is turned on. Off has no days, so from Off it is the default, never the
 * field's text: that text is reset only after the screen has caught up with Off, and a change can land before it.
 */
export const daysWhenTurnedOn = (current: number | null, draft: string): number =>
  current === null ? DEFAULT_DAYS : Number(draft) || DEFAULT_DAYS;

type Policy = { mode?: string; rules?: Record<string, unknown> };
const policy = (value: unknown): Policy => value !== null && typeof value === "object" ? value as Policy : {};

type RuleKey = "settled_after_days" | "merged_after_days" | "unchanged_after_days";
type Rules = Record<RuleKey, number | null>;
type Mode = "off" | "custom" | "inherit";
/**
 * The three rules, in the order the page shows them. Merged's helper names the project's checked-out branch in the frame
 * ("main"); the page does not know that branch, so it says it in general words.
 */
const RULES: { key: RuleKey; name: string; help?: string }[] = [
  { key: "settled_after_days", name: "Settled" },
  { key: "merged_after_days", name: "Merged", help: "Needs the work merged into the checked-out branch with Git. A squash merge does not count." },
  { key: "unchanged_after_days", name: "Unchanged", help: "Nothing was done in the worktree since it was made." },
];
const NOTE = "Each rule counts its days from when the thread settled. 0 removes a worktree right after its thread settles.";
const DAYS_ERROR = "Enter a whole number from 0 to 3650.";
const OFF: Rules = { settled_after_days: null, merged_after_days: null, unchanged_after_days: null };

const validDays = (draft: string) => /^\d+$/.test(draft.trim()) && Number(draft) <= 3650;
const asDays = (value: unknown): number | null => typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 3650 ? value : null;
/** The older global Settled age in a storage_cleanup value; the fallback an Inherit checkout shows. */
const legacyAgeOf = (legacy: unknown): number | null =>
  asDays(legacy && typeof legacy === "object" && !Array.isArray(legacy) ? (legacy as Record<string, unknown>).worktree_settled_after_days : null);

/** The rules a policy value puts in force. Only Settled falls back to the older global age; Merged and Unchanged are Off unless a Custom policy sets them. */
function resolveRules(value: unknown, environment: unknown, legacyAge: number | null): Rules {
  const selected = policy(value);
  const own = selected.mode ? selected : policy(environment);
  if (own.mode === "off") return OFF;
  if (own.mode === "custom") return {
    settled_after_days: asDays(own.rules?.settled_after_days), merged_after_days: asDays(own.rules?.merged_after_days),
    unchanged_after_days: asDays(own.rules?.unchanged_after_days) };
  return { ...OFF, settled_after_days: legacyAge };
}
/** Whether a project has its own Off or Custom policy; an empty or absent one inherits. */
const modeOf = (value: unknown, own: boolean): Mode => {
  const selected = policy(value).mode;
  return own && (selected === "off" || selected === "custom") ? selected : "inherit";
};

/** Off or On, with the days a worktree stays after the thread settles (7 until set) beside it while On. */
function RuleSelect({ label, current, disabled, set }: { label: string; current: number | null; disabled: boolean; set(days: number | null): void }) {
  const [draft, setDraft] = useState(String(current ?? DEFAULT_DAYS));
  const [touched, setTouched] = useState(false);
  useEffect(() => { setDraft(String(current ?? DEFAULT_DAYS)); setTouched(false); }, [current]);
  const invalid = !validDays(draft) && (touched || draft.trim() !== "");
  const commit = () => {
    if (current === null) return;
    if (!validDays(draft)) { setTouched(true); return; }
    const next = Number(draft);
    setDraft(String(next));
    if (next !== current) set(next);
  };
  const errorId = `${label.replace(/\W+/g, "-")}-days-error`;
  return <span className="cleanup-rule-control">
    <span className="set-inline-control">
      <NativeSelect
        ariaLabel={label}
        disabled={disabled}
        value={current === null ? "off" : "on"}
        options={[
          { value: "off", label: "Off" },
          { value: "on", label: "On" },
        ]}
        onChange={(next) => set(next === "on" ? daysWhenTurnedOn(current, draft) : null)}
      />
      {current !== null ? <span className="unit-field">
        <input type="number" min={0} max={3650} step={1} aria-label={`${label}: days`} disabled={disabled} value={draft}
          aria-invalid={invalid || undefined} aria-describedby={invalid ? errorId : undefined}
          onChange={(event) => setDraft(event.target.value)} onBlur={commit}
          onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); event.currentTarget.blur(); } }} />
        <span className="t3" aria-hidden>days</span>
      </span> : null}
    </span>
    {invalid ? <span id={errorId} role="alert" className="field-error">{DAYS_ERROR}</span> : null}
  </span>;
}

/** The mode of one project: Off, Custom or Inherit (Mixed while the checkouts of one project disagree). */
function ModeSelect({ label, mode, mixed, disabled, allowInherit = true, set }: {
  label: string; mode: Mode; mixed?: boolean; disabled: boolean; allowInherit?: boolean; set(next: Mode): void;
}) {
  return <NativeSelect
    ariaLabel={label}
    disabled={disabled}
    value={mixed ? "mixed" : mode}
    options={[
      ...(mixed ? [{ value: "mixed", label: "Mixed", disabled: true }] : []),
      { value: "off", label: "Off" },
      { value: "custom", label: "Custom" },
      ...(allowInherit ? [{ value: "inherit", label: "Inherit" }] : []),
    ]}
    onChange={(next) => set(next as Mode)}
  />;
}

/** The three rule rows under a project: editable under Custom, the environment's values in muted text under Inherit, none under Off. */
function RuleRows({ mode, rules, scopeLabel, disabled, setRule }: {
  mode: Mode; rules: Rules; scopeLabel?: string; disabled: boolean; setRule(key: RuleKey, days: number | null): void;
}) {
  if (mode === "off") return null;
  return <>{RULES.map(({ key, name, help }) => <div key={key} role="row" className="set-tr cleanup-rule">
    <span role="cell" className="cleanup-rule-name">
      <span className={mode === "custom" ? "t2" : "t3"}>{name}</span>
      {help ? <span className="t3 cleanup-rule-help">{help}</span> : null}
    </span>
    {mode === "custom"
      ? <span role="cell"><RuleSelect label={scopeLabel ? `${name} for ${scopeLabel}` : name} current={rules[key]} disabled={disabled} set={(days) => setRule(key, days)} /></span>
      : <span role="cell" className="t3">{rules[key] === null ? "Off" : `${rules[key]} ${rules[key] === 1 ? "day" : "days"}`}</span>}
  </div>)}</>;
}

/** The edit a mode change saves. Custom keeps what is in force now, so choosing it removes nothing and starts nothing by surprise. */
const modeEdit = (mode: Mode, rules: Rules | null): PreferenceEdit =>
  mode === "off" ? { op: "set", value: { mode: "off" } } : mode === "inherit" ? { op: "inherit" }
    : { op: "set", value: rules ? { mode: "custom", rules } : { mode: "custom" } };
/** What the page rendered for one checkout: its own policy value (when it has one), which a save must still find in place. */
type Seen = { id: string; value: JsonValue; own: boolean };
type MemberState = { mode: Mode; rules: Rules; seen: Seen };
/** Whether the checkouts of one project are not all under the same policy. */
const differs = (states: MemberState[]): boolean => states.some((state) => state.mode !== states[0]!.mode
  || (state.mode !== "off" && RULES.some(({ key }) => state.rules[key] !== states[0]!.rules[key])));
/**
 * Moving a Mixed project to Custom saves each checkout's own rules, one save per checkout: a single save would give every
 * checkout the same rules. A checkout that is Off gets every rule Off, even when an earlier Custom policy left rules behind,
 * so choosing Custom never starts a cleanup that is not running now.
 */
const customPerCheckout = (members: { id: string; state: MemberState }[]): CleanupStep[] =>
  members.map(({ id, state }) => ({ projectId: id, edit: modeEdit("custom", state.rules), seen: [{ ...state.seen, id }] }));
/** One save: its edit, the checkout it is for (null for the whole selection) and what the page showed of the checkouts it changes. */
type CleanupStep = { projectId: string | null; edit: PreferenceEdit; seen: Seen[] };
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const CHANGED_ELSEWHERE = "Settings changed. Reload before saving.";
/**
 * Writes one step against the revision of the state the page rendered. A checkout or group has no revision in the page's
 * snapshot, so it is read now, and the edit goes out only while that read still shows what was rendered (the environment's
 * policy and each checkout's own value). If another client changed it, nothing is sent and the page shows its usual
 * changed-elsewhere conflict; steps already written stay written.
 */
async function writeStep(target: ProjectScopesQuery, step: CleanupStep, key: string, environment: unknown, legacyAge: number | null): Promise<void> {
  const fresh = await queryPreferences({ scope: target, keys: [key, "storage_cleanup"] });
  const current = fresh.rows.find((entry) => entry.key === key);
  if (!current) return;
  const legacyNow = legacyAgeOf(fresh.rows.find((entry) => entry.key === "storage_cleanup")?.environment.value);
  const unchanged = legacyNow === legacyAge && same(current.environment.value, environment) && current.members.length === step.seen.length
    && step.seen.every((seen) => {
      const member = current.members.find((entry) => entry.project_id === seen.id);
      const own = member?.view.source === "project";
      return member !== undefined && own === seen.own && (!own || same(member.view.value, seen.value));
    });
  if (!unchanged) throw new ApiFailure("settings_conflict", CHANGED_ELSEWHERE, 409);
  await updatePreferences({
    scope: target, membership_version: fresh.catalog.version, if_match: { [key]: current.revision }, edits: { [key]: step.edit } });
}
/** Throws the changed-elsewhere conflict when the older global age the page rendered has moved. */
async function checkLegacyAge(query: ProjectScopesQuery, legacyAge: number | null): Promise<void> {
  const fresh = await queryPreferences({ scope: query, keys: ["storage_cleanup"] });
  if (legacyAgeOf(fresh.rows.find((entry) => entry.key === "storage_cleanup")?.environment.value) !== legacyAge) {
    throw new ApiFailure("settings_conflict", CHANGED_ELSEWHERE, 409);
  }
}
/** One rule's edit; the service merges it into the project's rules and leaves the others as they are. */
const ruleEdit = (key: RuleKey, days: number | null): PreferenceEdit => ({ op: "set", value: { mode: "custom", rules: { [key]: days } } });

export function WorktreeCleanup() {
  const scope = useSettingsScope();
  const query = scope?.query ?? {};
  return <CleanupRules key={JSON.stringify(query)} query={query} />;
}

function CleanupRules({ query }: { query: ProjectScopesQuery }) {
  const scope = useSettingsScope();
  const read = useAsync("worktree-cleanup", (signal) => queryPreferences(
    { scope: query, keys: ["worktree_cleanup", "storage_cleanup"] }, signal), { keep: true });
  const device = useAsync("settings-environment-label", (signal) => api.info(signal), { keep: true });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  if (read.status === "loading") return <Loading label="Loading cleanup settings" rows={2} />;
  if (read.status === "error") return <ErrorState title="Couldn't load settings" failure={read.error} onRetry={read.reload} />;
  const snapshot = read.data;
  const row = snapshot.rows.find((entry) => entry.key === "worktree_cleanup");
  if (!row) return null;
  const legacy = snapshot.rows.find((entry) => entry.key === "storage_cleanup")?.environment.value;
  const legacyAge = legacyAgeOf(legacy);
  const all = snapshot.catalog.selection.kind === "all_projects";
  const disabled = busy || read.refreshing || snapshot.catalog.selection.kind === "unavailable";
  const environment = row.environment.value;
  const rulesOf = (value: unknown) => resolveRules(value, environment, legacyAge);
  const from = device.data?.environment_label ?? "this device";
  const guard = async (write: () => Promise<void>): Promise<boolean> => {
    if (disabled || pending.current) return false;
    pending.current = true; setBusy(true); setError(null);
    try {
      await write();
      useUi.getState().bumpPreferencesRevision();
      if (mounted.current) read.reload();
      return true;
    } catch (failure) {
      if (mounted.current) {
        const reason = toFailure(failure); setError(reason.message);
        if (reason.status === 409) { read.reload(); scope?.reload(); }
      }
      return false;
    } finally { pending.current = false; if (mounted.current) setBusy(false); }
  };
  const put = (target: ProjectScopesQuery, version: string, current: ScopedPreferenceRow, edit: PreferenceEdit) =>
    updatePreferences({
      scope: target, membership_version: version, if_match: { [current.key]: current.revision }, edits: { [current.key]: edit } });
  const environmentValue = row.environment.value;
  const retry = error ? <p role="alert" className="field-error">{error} <NativeButton size="sm" disabled={disabled} onClick={read.reload}>Retry</NativeButton></p> : null;
  const saveGlobal = (edit: PreferenceEdit, withLegacy = false) => {
    void guard(async () => {
      if (withLegacy) await checkLegacyAge(query, legacyAge);
      await put(query, snapshot.catalog.version, row, edit);
    });
  };
  if (all) return <ProjectsTable row={row} groups={snapshot.catalog.groups} rulesOf={rulesOf} legacyAge={legacyAge} from={from} disabled={disabled} retry={retry}
    writeGlobal={saveGlobal}
    write={(group, steps) => guard(async () => {
      for (const step of steps) {
        const target: ProjectScopesQuery = { selection: step.projectId === null ? { kind: "project_group", group_key: group.key }
          : { kind: "checkout", group_key: group.key, project_id: step.projectId } };
        await writeStep(target, step, row.key, environmentValue, legacyAge);
      }
    })} />;
  const states = row.members.map((member): MemberState => {
    const own = member.view.source === "project";
    return { mode: modeOf(member.view.value, own), rules: rulesOf(member.view.value), seen: { id: member.project_id ?? "", value: member.view.value, own } };
  });
  const first = states[0] ?? { mode: "inherit" as Mode, rules: rulesOf(environment), seen: { id: "", value: null, own: false } };
  const mixed = differs(states);
  const view = row.members[0]?.view ?? row.environment;
  const save = (edit: PreferenceEdit, withLegacy = false) => {
    void guard(async () => {
      if (withLegacy) await checkLegacyAge(query, legacyAge);
      await put(query, snapshot.catalog.version, row, edit);
    });
  };
  const groupKey = snapshot.catalog.selection.kind === "project_group" ? snapshot.catalog.selection.group_key : null;
  const saveEach = (steps: CleanupStep[]) => {
    if (groupKey === null) return;
    void guard(async () => {
      for (const step of steps) {
        const target: ProjectScopesQuery = { selection: { kind: "checkout", group_key: groupKey, project_id: step.projectId ?? "" } };
        await writeStep(target, step, row.key, environmentValue, legacyAge);
      }
    });
  };
  const change = (next: Mode) => {
    if (mixed && next === "custom") {
      saveEach(customPerCheckout(row.members.flatMap((member, index) => member.project_id ? [{ id: member.project_id, state: states[index]! }] : [])));
    } else save(modeEdit(next, mixed ? null : first.rules), next === "custom");
  };
  return <SettingGroup>
    {retry}
    <SettingRow title={TITLE} actions={
      <div className="setting-inheritance-actions">
        <PreferenceInheritance row={{ key: row.key, title: TITLE }} view={view} global={row.environment} members={row.members} mixed={mixed}
          disabled={disabled} onResetOverrides={() => undefined} />
      </div>}>
      <ModeSelect label={TITLE} mode={first.mode} mixed={mixed} disabled={disabled}
        set={change} />
      {!mixed && first.mode === "inherit" ? <span className="t3">from {from}</span> : null}
    </SettingRow>
    {!mixed ? <div role="table" aria-label="Worktree cleanup rules" className="set-tbl cleanup">
      <RuleRows mode={first.mode} rules={first.rules} disabled={disabled} setRule={(key, days) => save(ruleEdit(key, days))} />
    </div> : null}
    <div className="t3 cleanup-note">{NOTE}</div>
  </SettingGroup>;
}

/** Global default plus per-project overrides in All projects scope so users can edit the device default directly. */
function ProjectsTable({ row, groups, rulesOf, legacyAge, from, writeGlobal, write, disabled, retry }: {
  row: ScopedPreferenceRow;
  groups: ProjectScopeGroup[];
  rulesOf(value: unknown): Rules;
  legacyAge: number | null;
  from: string;
  writeGlobal(edit: PreferenceEdit, withLegacy?: boolean): void;
  write(group: ProjectScopeGroup, steps: CleanupStep[]): Promise<boolean>;
  disabled: boolean;
  retry: React.ReactNode;
}) {
  const envPolicy = policy(row.environment.value);
  const envRules = rulesOf(row.environment.value);
  const envMode: "off" | "custom" = envPolicy.mode === "custom" || (!envPolicy.mode && legacyAge !== null) ? "custom" : "off";
  return <div id="source-control-automatic-worktree-cleanup" tabIndex={-1}><SettingGroup>
    {retry}
    <SettingRow
      title={`Default (${from})`}
      description="Applies to every project set to Inherit."
    >
      <ModeSelect
        label={`${TITLE} default (${from})`}
        mode={envMode}
        allowInherit={false}
        disabled={disabled}
        set={(next) => {
          if (next === "off") writeGlobal(modeEdit("off", null));
          else if (next === "custom") writeGlobal(modeEdit("custom", envRules), !envPolicy.mode);
        }}
      />
    </SettingRow>
    {envMode === "custom" ? (
      <div role="table" aria-label={`Default worktree cleanup rules (${from})`} className="set-tbl cleanup">
        <RuleRows mode="custom" rules={envRules} scopeLabel={from} disabled={disabled} setRule={(key, days) => writeGlobal(ruleEdit(key, days))} />
      </div>
    ) : null}
    <div role="table" aria-label="Automatic worktree cleanup by project" className="set-tbl cleanup">
      <div role="row" className="set-tr h"><span role="columnheader">Project and cleanup rules</span><span role="columnheader">{TITLE}</span></div>
      {groups.map((group) => {
        // Every checkout of the group is read on its own: its override, else the environment's policy.
        const overrides = group.members.map((member) => row.overrides.find((entry) => entry.project_id === member.project_id));
        const states = overrides.map((entry): MemberState => {
          const value: JsonValue = entry ? entry.value : row.environment.value;
          return { mode: modeOf(value, entry !== undefined), rules: rulesOf(value), seen: { id: "", value, own: entry !== undefined } };
        });
        const mixed = differs(states);
        const first = states[0] ?? { mode: "inherit" as Mode, rules: rulesOf(row.environment.value), seen: { id: "", value: null, own: false } };
        const seen = group.members.map((member, index) => ({ ...states[index]!.seen, id: member.project_id }));
        const override = overrides[0];
        const mode = first.mode;
        const rules = first.rules;
        const view = override ? { ...row.environment, value: override.value, source: "project" } : row.environment;
        return <Fragment key={group.key}>
          <div role="row" className="set-tr">
            <span role="cell">{group.label}</span>
            <span role="cell" className="set-inline-control">
              <span className="setting-inheritance-actions">
                <PreferenceInheritance row={{ key: row.key, title: TITLE }} view={view} global={row.environment} mixed={mixed} disabled={disabled}
                  onResetOverrides={() => undefined} />
              </span>
              <ModeSelect label={`${TITLE} for ${group.label}`} mode={mode} mixed={mixed} disabled={disabled} set={(next) => {
                void write(group, mixed && next === "custom"
                  ? customPerCheckout(group.members.map((member, index) => ({ id: member.project_id, state: states[index]! })))
                  : [{ projectId: null, edit: modeEdit(next, mixed ? null : rules), seen }]);
              }} />
              {!mixed && mode === "inherit" ? <span className="t3">from {from}</span> : null}
            </span>
          </div>
          {!mixed ? <RuleRows mode={mode} rules={rules} scopeLabel={group.label} disabled={disabled}
            setRule={(key, days) => { void write(group, [{ projectId: null, edit: ruleEdit(key, days), seen }]); }} /> : null}
        </Fragment>;
      })}
    </div>
    <div className="t3 cleanup-note">{NOTE}</div>
  </SettingGroup></div>;
}
