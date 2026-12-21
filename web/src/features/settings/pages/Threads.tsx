import { settingsLabel } from "../settingsSearch";
import { useEffect, useState } from "react";
import { api } from "../api";
import type { ServerSettings } from "../../../api/types";
import type { SnoozePreset } from "../../../generated/SnoozePreset";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";
import { ErrorState, Loading } from "../../../product/ui/states";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { useUi } from "../../../product/state/ui";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { Toggle } from "../sections/parts";
import { HistoryImport } from "../maintenance/HistoryImport";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { TextGenerators } from "./TextGenerators";

const AFTER_DAYS: { value: number | null; label: string }[] = [
  { value: null, label: "Never" },
  { value: 1, label: "After 1 day" },
  { value: 3, label: "After 3 days" },
  { value: 7, label: "After 7 days" },
  { value: 30, label: "After 30 days" },
];

const MAX_PRESETS = 8;
const MAX_MINUTES = 30 * 24 * 60;
const HANDOFF_TOKEN_MIN = 1024;
const HANDOFF_TOKEN_MAX = 64_000;
const HANDOFF_TOKEN_DEFAULT = 16_000;
const HANDOFF_TOKEN_PRESETS: readonly { value: string; label: string }[] = [
  { value: "1024", label: "1K" },
  { value: "4000", label: "4K" },
  { value: "8000", label: "8K" },
  { value: "16000", label: "16K (default)" },
  { value: "32000", label: "32K" },
  { value: "64000", label: "64K" },
];

function HandoffTokenBudgetControl({
  value,
  save,
  disabled,
}: {
  value: unknown;
  save(next: number): void;
  disabled: boolean;
}) {
  const stored = typeof value === "number" && Number.isFinite(value)
    ? Math.min(HANDOFF_TOKEN_MAX, Math.max(HANDOFF_TOKEN_MIN, Math.round(value)))
    : HANDOFF_TOKEN_DEFAULT;
  const [draft, setDraft] = useState(String(stored));
  useEffect(() => { setDraft(String(stored)); }, [stored]);

  const matchedPreset = HANDOFF_TOKEN_PRESETS.find((preset) => Number(preset.value) === stored)?.value;
  const selectOptions = matchedPreset
    ? [...HANDOFF_TOKEN_PRESETS]
    : [...HANDOFF_TOKEN_PRESETS, { value: String(stored), label: `${stored.toLocaleString()} (custom)` }];

  const commitDraft = () => {
    const text = draft.trim();
    const typed = Number(text);
    if (text === "" || !Number.isFinite(typed)) {
      setDraft(String(stored));
      return;
    }
    const clamped = Math.min(HANDOFF_TOKEN_MAX, Math.max(HANDOFF_TOKEN_MIN, Math.round(typed)));
    setDraft(String(clamped));
    if (clamped !== value) save(clamped);
  };

  return (
    <span className="unit-field">
      <NativeSelect
        ariaLabel="Handoff token budget preset"
        value={String(stored)}
        disabled={disabled}
        options={selectOptions}
        onChange={(next) => {
          const num = Number(next);
          if (!Number.isFinite(num)) return;
          const clamped = Math.min(HANDOFF_TOKEN_MAX, Math.max(HANDOFF_TOKEN_MIN, Math.round(num)));
          setDraft(String(clamped));
          if (clamped !== value) save(clamped);
        }}
      />
      <input
        type="number"
        min={HANDOFF_TOKEN_MIN}
        max={HANDOFF_TOKEN_MAX}
        step={1}
        aria-label={settingsLabel("threads-handoff-token-budget")}
        disabled={disabled}
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commitDraft}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            commitDraft();
          }
        }}
      />
      <span className="t3">tokens</span>
    </span>
  );
}

/** The choices a thread's Snooze menu offers, in this order. */
const lengthText = (minutes: number) =>
  minutes % 60 === 0 ? `${minutes / 60} ${minutes === 60 ? "hour" : "hours"}` : `${minutes} ${minutes === 1 ? "minute" : "minutes"}`;

/** The choices a thread's Snooze menu offers, in this order. */
function SnoozePresets({ presets, save, disabled, onSwitchGlobal }: {
  presets: SnoozePreset[];
  save(next: SnoozePreset[]): Promise<boolean>;
  disabled?: boolean;
  onSwitchGlobal?: () => void;
}) {
  const [label, setLabel] = useState("");
  const [minutes, setMinutes] = useState("");
  const [saving, setSaving] = useState(false);
  const minutesNumber = Number(minutes);
  const valid = label.trim() !== "" && minutes.trim() !== "" && Number.isInteger(minutesNumber)
    && minutesNumber > 0 && minutesNumber <= MAX_MINUTES;
  return (
    <>
      <p className="set-grp">Snooze presets</p>
      {disabled ? (
        <p className="setting-line-desc">
          Applies to this device. Switch to All projects to edit snooze presets.
          {onSwitchGlobal ? <>{" "}<Button small tone="quiet" onClick={onSwitchGlobal}>Switch to All projects</Button></> : null}
        </p>
      ) : null}
      <fieldset className="preference-control" disabled={disabled || saving}>
        <SettingGroup>
          {presets.map((preset, index) => (
            <SettingRow key={`${index}:${preset.label}:${preset.minutes}`} title={preset.label}>
              <span className="t3">{lengthText(preset.minutes)}</span>
              <Button small tone="quiet" aria-label={`Remove ${preset.label}`} onClick={() => save(presets.filter((entry) => entry !== preset))}>
                Remove
              </Button>
            </SettingRow>
          ))}
        </SettingGroup>
        <div className="set-add" aria-label={settingsLabel("threads-add-a-preset")} id="threads-add-a-preset" tabIndex={-1}>
          <input aria-label="Preset name" placeholder="Name" value={label} onChange={(event) => setLabel(event.target.value)} />
          <input aria-label="Preset minutes" type="number" min="1" step="1" placeholder="Minutes" value={minutes} onChange={(event) => setMinutes(event.target.value)} />
          <Button
            small
            disabled={!valid || presets.length >= MAX_PRESETS}
            onClick={() => {
              if (!valid || saving) return;
              setSaving(true);
              void save([...presets, { label: label.trim(), minutes: minutesNumber }]).then((saved) => {
                if (saved) {
                  setLabel("");
                  setMinutes("");
                }
              }).finally(() => setSaving(false));
            }}
          >
            Add
          </Button>
        </div>
      </fieldset>
    </>
  );
}

export function ThreadsSection() {
  const scope = useSettingsScope();
  const settings = useAsync("server-settings", (signal) => api.settings(signal), { keep: true });
  const [error, setError] = useState<string | null>(null);
  const folders = useUi((state) => state.projectFolders);
  const setPrefs = useUi((state) => state.setPrefs);
  const projectScoped = scope?.active && scope.query.selection && scope.query.selection.kind !== "all_projects";

  const save = (change: (current: ServerSettings) => ServerSettings): Promise<boolean> => {
    setError(null);
    return api.updateSettings(change).then((next) => {
      settings.setData(next);
      return true;
    }, (failure: unknown) => {
      setError(toFailure(failure).message);
      return false;
    });
  };

  if (settings.status === "loading") return <Loading label="Loading thread settings" rows={3} />;
  if (settings.status === "error") {
    return <ErrorState title="Couldn't load thread settings" failure={settings.error} onRetry={settings.reload} />;
  }
  const data = settings.data;
  return (
    <>
      <SettingGroup>
        <Toggle
          title={settingsLabel("threads-group-by-project")}
          description="In the sidebar"
          on={folders}
          set={(on) => setPrefs({ projectFolders: on })}
        />
      </SettingGroup>
      <PreferenceGroups groups={[{ title: "", rows: [
        { key: "auto_thread_titles", title: settingsLabel("threads-name-new-threads"), description: "From the first message" },
      ] }]} />
      <HistoryImport inSettings />
      <PreferenceGroups groups={[{ title: "", rows: [
        { key: "auto_settle_after_days", title: settingsLabel("threads-settle-idle-threads"),
          description: "Move a thread out of the way after it has been idle",
          options: AFTER_DAYS.map((entry) => ({ value: entry.value === null ? "" : String(entry.value), label: entry.label })),
          parse: (value) => value === "" ? null : Number(value) },
        { key: "auto_settle_on_merge", title: settingsLabel("threads-settle-on-merge"),
          description: "When its pull request merges" },
        { key: "auto_settle_keep_pull_requests", title: settingsLabel("threads-keep-pull-requests"),
          description: "Never settle a thread whose pull request is still open" },
        { key: "enable_agent_browser_access", title: settingsLabel("threads-agent-browser-access"),
          description: "Agents can open pages and click in the Browser panel" },
        { key: "continue_threads_after_update", title: settingsLabel("threads-continue-after-update"),
          description: "Resume threads the update interrupted" },
        { key: "project_title_instructions", title: settingsLabel("threads-title-instructions"),
          description: "How a thread’s name is written", multiline: true },
      ] }, { title: "Context", rows: [
        { key: "context_recovery_host_trigger", title: settingsLabel("threads-recover-context"),
          description: "Compact a finished thread automatically when the host finds its context nearly full" },
        { key: "context_handoff_token_cap", title: settingsLabel("threads-handoff-token-budget"),
          description: "Token budget carried forward when switching engines, forking, or rotating sessions (1K–64K)",
          render: (value, save, control) => (
            <HandoffTokenBudgetControl
              value={value}
              save={save}
              disabled={control.disabled}
            />
          ) },
        { key: "context_handoff_auto_rotate", title: settingsLabel("threads-handoff-auto-rotate"),
          description: "Start a fresh session automatically with a structured handoff when the context window fills up" },
      ] }]} />
      <TextGenerators />
      <SnoozePresets
        presets={data.snooze_presets}
        disabled={Boolean(projectScoped)}
        onSwitchGlobal={scope ? () => scope.select(undefined) : undefined}
        save={(snooze_presets) => save((current) => ({ ...current, snooze_presets }))}
      />
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
    </>
  );
}
