import { useCallback, useEffect, useState } from "react";
import { queryPreferences, updatePreferences } from "../../../api/preferences";
import type { ScopedPreferenceRow } from "../../../generated/ScopedPreferenceRow";
import type { ScopedPreferencesResult } from "../../../generated/ScopedPreferencesResult";
import { toFailure } from "../../../lib/useAsync";
import { routeHref } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { LinkButton } from "../../../ui/controls";
import { NativeButton, ToggleSwitch } from "../../../ui/native";
import { lessonsApi } from "../lessons/api";
import { SettingLine } from "./CrewSettingsControls";

const CREW_PREF_KEYS = ["crew_turn_budget", "crew_min_free_gb"] as const;
type SaveError = { message: string; conflict: boolean };

function mergeRows(
  prev: ScopedPreferencesResult | null,
  next: ScopedPreferencesResult,
): ScopedPreferencesResult {
  if (!prev) return next;
  const byKey = new Map<string, ScopedPreferenceRow>(prev.rows.map((row) => [row.key, row]));
  for (const row of next.rows) byKey.set(row.key, row);
  return { catalog: next.catalog, rows: [...byKey.values()] };
}

/** Device-wide Crew limits, lessons toggle, review capacity, and link to operational Crew views. */
export function CrewAdvancedLimits({
  active,
  projectId,
  projectName,
  fallbackRepoId,
}: {
  active: boolean;
  projectId: string | null;
  projectName: string | null;
  fallbackRepoId?: string;
}) {
  const [prefs, setPrefs] = useState<ScopedPreferencesResult | null>(null);
  const [prefsLoading, setPrefsLoading] = useState(false);
  const [prefsError, setPrefsError] = useState<string | null>(null);
  const [prefsReload, setPrefsReload] = useState(0);

  const [budgetDraft, setBudgetDraft] = useState("");
  const [budgetSaving, setBudgetSaving] = useState(false);
  const [budgetStatus, setBudgetStatus] = useState<"saved" | null>(null);
  const [budgetError, setBudgetError] = useState<SaveError | null>(null);

  const [diskDraft, setDiskDraft] = useState("");
  const [diskSaving, setDiskSaving] = useState(false);
  const [diskStatus, setDiskStatus] = useState<"saved" | null>(null);
  const [diskError, setDiskError] = useState<SaveError | null>(null);

  const [lessonsState, setLessonsState] = useState<"idle" | "loading" | "missing" | "error" | "ready">("idle");
  const [useLessons, setUseLessons] = useState(false);
  const [lessonsSaving, setLessonsSaving] = useState(false);
  const [lessonsError, setLessonsError] = useState<string | null>(null);
  const [lessonsReload, setLessonsReload] = useState(0);

  useEffect(() => {
    if (!active) return;
    const abort = new AbortController();
    setPrefsLoading(true);
    setPrefsError(null);
    setBudgetError(null);
    setBudgetStatus(null);
    setDiskError(null);
    setDiskStatus(null);
    void queryPreferences({ scope: {}, keys: [...CREW_PREF_KEYS] }, abort.signal).then(
      (result) => {
        if (abort.signal.aborted) return;
        setPrefs(result);
        const budget = result.rows.find((row) => row.key === "crew_turn_budget")?.value;
        const disk = result.rows.find((row) => row.key === "crew_min_free_gb")?.value;
        setBudgetDraft(String(typeof budget === "number" && Number.isFinite(budget) ? budget : 0));
        setDiskDraft(String(typeof disk === "number" && disk > 0 ? disk : 5));
        setPrefsLoading(false);
      },
      (error: unknown) => {
        if (abort.signal.aborted) return;
        setPrefsError(toFailure(error).message);
        setPrefsLoading(false);
      },
    );
    return () => abort.abort();
  }, [active, prefsReload]);

  useEffect(() => {
    if (!active || !projectId) {
      setLessonsState("idle");
      setLessonsError(null);
      return;
    }
    const abort = new AbortController();
    setLessonsState("loading");
    setLessonsError(null);
    void lessonsApi.list(projectId, "all", abort.signal).then(
      (list) => {
        if (abort.signal.aborted) return;
        setUseLessons(list.use_lessons);
        setLessonsState("ready");
      },
      (error: unknown) => {
        if (abort.signal.aborted) return;
        const failure = toFailure(error);
        if (failure.status === 404) {
          setLessonsState("missing");
          return;
        }
        setLessonsError(failure.message);
        setLessonsState("error");
      },
    );
    return () => abort.abort();
  }, [active, projectId, lessonsReload]);

  const budgetRow = prefs?.rows.find((row) => row.key === "crew_turn_budget");
  const diskRow = prefs?.rows.find((row) => row.key === "crew_min_free_gb");
  const budgetStored = typeof budgetRow?.value === "number" && Number.isFinite(budgetRow.value) ? budgetRow.value : 0;
  // The service treats a legacy zero as the 5 GB default.
  const diskCurrent = typeof diskRow?.value === "number" && diskRow.value > 0 ? diskRow.value : 5;
  const diskGb = Number(diskDraft);
  const diskValid = Number.isInteger(diskGb) && diskGb >= 1 && diskGb <= 500;

  const reloadPrefs = useCallback(() => setPrefsReload((count) => count + 1), []);

  const commitBudget = useCallback(async () => {
    if (!prefs || !budgetRow || budgetSaving || prefsLoading) return;
    const text = budgetDraft.trim();
    const typed = Number(text);
    if (text === "" || !Number.isFinite(typed) || !Number.isInteger(typed) || typed < 0) {
      setBudgetDraft(String(budgetStored));
      setBudgetError(null);
      setBudgetStatus(null);
      return;
    }
    setBudgetDraft(String(typed));
    if (typed === budgetStored) {
      setBudgetError(null);
      return;
    }
    setBudgetSaving(true);
    setBudgetStatus(null);
    setBudgetError(null);
    try {
      const updated = await updatePreferences({
        scope: {},
        membership_version: prefs.catalog.version,
        if_match: { crew_turn_budget: budgetRow.revision },
        edits: { crew_turn_budget: { op: "set", value: typed } },
      });
      setPrefs((prev) => mergeRows(prev, updated));
      setBudgetStatus("saved");
      useUi.getState().bumpPreferencesRevision();
    } catch (error) {
      const failure = toFailure(error);
      setBudgetError({ message: failure.message, conflict: failure.status === 409 });
    } finally {
      setBudgetSaving(false);
    }
  }, [prefs, budgetRow, budgetSaving, prefsLoading, budgetDraft, budgetStored]);

  const commitDisk = useCallback(async () => {
    if (!prefs || !diskRow || diskSaving || prefsLoading || !diskValid || diskGb === diskCurrent) return;
    setDiskSaving(true);
    setDiskStatus(null);
    setDiskError(null);
    try {
      const updated = await updatePreferences({
        scope: {},
        membership_version: prefs.catalog.version,
        if_match: { crew_min_free_gb: diskRow.revision },
        edits: { crew_min_free_gb: { op: "set", value: diskGb } },
      });
      setPrefs((prev) => mergeRows(prev, updated));
      setDiskStatus("saved");
      useUi.getState().bumpPreferencesRevision();
    } catch (error) {
      const failure = toFailure(error);
      setDiskError({ message: failure.message, conflict: failure.status === 409 });
    } finally {
      setDiskSaving(false);
    }
  }, [prefs, diskRow, diskSaving, prefsLoading, diskValid, diskGb, diskCurrent]);

  const toggleLessons = useCallback(async (next: boolean) => {
    if (!projectId || lessonsSaving) return;
    setLessonsSaving(true);
    setLessonsError(null);
    try {
      const answer = await lessonsApi.setUse({ repo: projectId, use_lessons: next });
      setUseLessons(answer.use_lessons);
    } catch (error) {
      setLessonsError(toFailure(error).message);
    } finally {
      setLessonsSaving(false);
    }
  }, [projectId, lessonsSaving]);

  const repoForLinks = projectId ?? fallbackRepoId;
  const capacityHref = routeHref({ name: "settings", section: "crew", crewPage: "capacity", ...(repoForLinks ? { repo: repoForLinks } : {}) });
  const lessonsHref = routeHref({ name: "settings", section: "crew", crewPage: "lessons", ...(repoForLinks ? { repo: repoForLinks } : {}) });
  const crewHref = routeHref({ name: "crew", tab: "team", ...(projectId ? { repo: projectId } : {}) });
  const deviceScope = projectId ? "Applies to this device" : undefined;

  return (
    <>
      {prefsError ? (
        <div role="alert" className="field-error">
          Couldn’t load Crew device limits. {prefsError}{" "}
          <NativeButton variant="secondary" size="sm" onClick={() => setPrefsReload((count) => count + 1)}>Retry</NativeButton>
        </div>
      ) : null}

      <SettingLine
        id="crew-turn-budget"
        title="Crew turn budget"
        scope={deviceScope}
        description="Turns each crew may spend before new tasks pause; running tasks finish. 0 means no budget."
      >
        <div className="crew-limit-control">
          <span className="crew-unit-field">
            <input
              type="number"
              min={0}
              step={1}
              aria-label="Crew turn budget"
              value={budgetDraft}
              disabled={!budgetRow || budgetSaving || prefsLoading}
              onChange={(event) => {
                setBudgetDraft(event.target.value);
                setBudgetStatus(null);
              }}
              onBlur={() => void commitBudget()}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  event.currentTarget.blur();
                }
              }}
            />
            <span className="crew-unit">turns</span>
          </span>
          {budgetStatus === "saved" ? <span role="status" className="crew-setting-desc">Saved</span> : null}
          {budgetError ? (
            <span role="alert" className="field-error">
              {budgetError.message}{" "}
              {budgetError.conflict ? (
                <NativeButton variant="ghost" size="sm" disabled={prefsLoading} onClick={reloadPrefs}>Reload</NativeButton>
              ) : (
                <NativeButton variant="ghost" size="sm" disabled={budgetSaving} onClick={() => void commitBudget()}>Retry</NativeButton>
              )}
            </span>
          ) : null}
        </div>
      </SettingLine>

      <SettingLine
        id="crew-free-disk-space"
        title="Free disk space Crew needs"
        scope={deviceScope}
        description="Pause new runs and worktrees below this free space on this device (1–500 GB)."
      >
        <div className="crew-limit-control">
          <form
            className="crew-unit-field"
            aria-label="Free disk space Crew needs"
            onSubmit={(event) => {
              event.preventDefault();
              void commitDisk();
            }}
          >
            <input
              type="number"
              aria-label="Free disk space Crew needs"
              min={1}
              max={500}
              step={1}
              required
              value={diskDraft}
              disabled={!diskRow || diskSaving || prefsLoading}
              aria-invalid={diskRow ? !diskValid : undefined}
              onChange={(event) => {
                setDiskDraft(event.target.value);
                setDiskStatus(null);
              }}
            />
            <span className="crew-unit">GB</span>
            <NativeButton type="submit" size="sm" disabled={!diskRow || !diskValid || diskGb === diskCurrent || diskSaving || prefsLoading}>
              Save
            </NativeButton>
          </form>
          {diskStatus === "saved" ? <span role="status" className="crew-setting-desc">Saved</span> : null}
          {diskError ? (
            <span role="alert" className="field-error">
              {diskError.message}{" "}
              {diskError.conflict ? (
                <NativeButton variant="ghost" size="sm" disabled={prefsLoading} onClick={reloadPrefs}>Reload</NativeButton>
              ) : (
                <NativeButton variant="ghost" size="sm" disabled={diskSaving} onClick={() => void commitDisk()}>Retry</NativeButton>
              )}
            </span>
          ) : null}
        </div>
      </SettingLine>

      <SettingLine
        id="crew-review-capacity"
        title="Review capacity"
        description="Limit how many changes can wait for review before Crew slows new Low-priority starts."
      >
        <LinkButton small href={capacityHref} aria-label="Configure Review capacity">Configure</LinkButton>
      </SettingLine>

      {projectId && projectName ? (
        lessonsState !== "missing" ? (
          <SettingLine
            id="crew-use-lessons"
            title="Use lessons"
            description={`Include learned lessons in ${projectName} task briefs. Existing lessons stay saved when off.`}
          >
            <div className="crew-limit-control">
              <div className="crew-switch-wrap">
                <LinkButton small href={lessonsHref} aria-label="View Lessons">View</LinkButton>
                <span className="crew-switch-label">{lessonsSaving ? "Saving…" : useLessons ? "On" : "Off"}</span>
                <ToggleSwitch
                  className="crew-table-toggle"
                  hideLabel
                  label={`Use lessons in ${projectName}`}
                  checked={useLessons}
                  disabled={lessonsState !== "ready" || lessonsSaving}
                  onChange={(checked) => void toggleLessons(checked)}
                />
              </div>
              {lessonsError ? (
                <span role="alert" className="field-error">
                  {lessonsError}{" "}
                  {lessonsState === "error" ? (
                    <NativeButton variant="secondary" size="sm" onClick={() => setLessonsReload((count) => count + 1)}>Retry</NativeButton>
                  ) : null}
                </span>
              ) : null}
            </div>
          </SettingLine>
        ) : null
      ) : (
        <SettingLine
          id="crew-use-lessons"
          title="Use lessons"
          description="Include learned lessons in task briefs per repository. Select a project above to toggle."
        >
          {repoForLinks ? <LinkButton small href={lessonsHref} aria-label="Open Lessons">Open lessons</LinkButton> : null}
        </SettingLine>
      )}

      <SettingLine
        id="crew-workspace-link"
        title="Autopilot, coverage & escapes"
        description="Operational dashboards, review coverage, and escape triage live in Crew."
      >
        <LinkButton small href={crewHref} aria-label="Open Crew">Open Crew</LinkButton>
      </SettingLine>
    </>
  );
}
