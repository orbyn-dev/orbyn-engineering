import { useEffect, useRef, useState, type ReactNode } from "react";
import type { JsonValue } from "../../../api/types";
import type { PreferenceEdit } from "../../../generated/PreferenceEdit";
import type { ScopedPreferenceRow } from "../../../generated/ScopedPreferenceRow";
import { isMacClient } from "../../../lib/platform";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { ErrorState, Loading } from "../../../product/ui/states";
import { NativeButton, ToggleSwitch } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { queryPreferences, updatePreferences } from "../api";
import { SearchEngineRows } from "./BrowserSearchEngineRows";

const ZOOM_MIN = 0.25;
const ZOOM_MAX = 3;
type FailedSave = { key: string; edit: PreferenceEdit; message: string; canRetry: boolean };

function overrideSummary(row: ScopedPreferenceRow): string | null {
  if (row.overrides.length === 0) return row.mixed ? "Overridden in one or more projects." : null;
  const shown = row.overrides.slice(0, 3).map((entry) => entry.name);
  const extra = row.overrides.length - shown.length;
  const names = extra > 0 ? `${shown.join(", ")}, +${extra} more` : shown.join(", ");
  return `Overridden in ${row.overrides.length} ${row.overrides.length === 1 ? "project" : "projects"} (${names}).`;
}

function Row({ title, description, note, actions, children }: {
  title: string; description: string; note?: string | null; actions?: ReactNode; children: ReactNode;
}) {
  return (
    <div className="setting-line">
      <div className="setting-line-text">
        <span className="setting-line-title">{title}</span>
        <span className="setting-line-desc">{description}</span>
        {note || actions ? <div className="setting-line-meta">{note ? <span className="setting-line-note">{note}</span> : null}{actions}</div> : null}
      </div>
      <div className="setting-line-control">{children}</div>
    </div>
  );
}

function ZoomInput({ value, resetTick, disabled, onSave }: { value: unknown; resetTick: number; disabled: boolean; onSave(next: number): void }) {
  const stored = typeof value === "number" && Number.isFinite(value) ? value : undefined;
  const [draft, setDraft] = useState(stored !== undefined ? String(stored) : "");
  useEffect(() => { setDraft(stored !== undefined ? String(stored) : ""); }, [stored, resetTick]);
  return (
    <span className="unit-field">
      <input
        type="number" min={ZOOM_MIN} max={ZOOM_MAX} step="any" aria-label="Preview zoom" disabled={disabled} value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={() => {
          const text = draft.trim(), typed = Number(text);
          if (text === "" || !Number.isFinite(typed)) { setDraft(stored !== undefined ? String(stored) : ""); return; }
          const next = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, typed));
          setDraft(String(next));
          if (next !== value) onSave(next);
        }}
      />
      <span className="t3">×</span>
    </span>
  );
}

/** Unified Browser settings owned by `#/plugins/browser`. */
export function BrowserSettingsGroup() {
  const mac = isMacClient();
  const keys = mac
    ? ["preview_appearance", "preview_zoom", "enable_agent_browser_access", "open_web_links_in_app"]
    : ["preview_appearance", "preview_zoom", "enable_agent_browser_access"];
  const prefs = useAsync(`plugins-browser-prefs:${keys.join(",")}`, (signal) => queryPreferences({ scope: {}, keys }, signal), { keep: true });
  const linkTarget = useUi((state) => state.linkTarget);
  const autoFloat = useUi((state) => state.autoFloatPreview);
  const setPrefs = useUi((state) => state.setPrefs);
  const [savingKey, setSavingKey] = useState<string | null>(null);
  const [failedSave, setFailedSave] = useState<FailedSave | null>(null);
  const [zoomResetTick, setZoomResetTick] = useState(0);
  const pending = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);

  const rowOf = (key: string) => prefs.data?.rows.find((entry) => entry.key === key);
  const commitEdit = async (row: ScopedPreferenceRow | undefined, edit: PreferenceEdit) => {
    if (!row || !prefs.data || pending.current) return;
    pending.current = true;
    setSavingKey(row.key);
    setFailedSave(null);
    try {
      const changed = await updatePreferences({
        scope: {}, membership_version: prefs.data.catalog.version, if_match: { [row.key]: row.revision }, edits: { [row.key]: edit },
      });
      useUi.getState().bumpPreferencesRevision();
      if (mounted.current) {
        prefs.setData({ ...prefs.data, catalog: changed.catalog, rows: prefs.data.rows.map((existing) => changed.rows.find((updated) => updated.key === existing.key) ?? existing) });
      }
    } catch (failure) {
      if (mounted.current) {
        const problem = toFailure(failure);
        setFailedSave({ key: row.key, edit, message: problem.message, canRetry: problem.status !== 409 });
        if (problem.status === 409) { prefs.reload(); if (row.key === "preview_zoom") setZoomResetTick((n) => n + 1); }
      }
    } finally {
      pending.current = false;
      if (mounted.current) setSavingKey(null);
    }
  };
  const saveValue = (row: ScopedPreferenceRow | undefined, value: JsonValue) => void commitEdit(row, { op: "set", value });

  const appearanceRow = rowOf("preview_appearance");
  const zoomRow = rowOf("preview_zoom");
  const agentBrowserRow = rowOf("enable_agent_browser_access");
  const macLinksRow = rowOf("open_web_links_in_app");
  const busy = savingKey !== null || prefs.refreshing;

  return (
    <section className="plugins-detail-card" aria-label="Browser settings">
      <h2>Browser settings</h2>
      <div className="setting-list">
        {prefs.status === "ready" && appearanceRow ? (
          <Row title="Preview appearance" description="Appearance of new Browser tabs.">
            <Segmented
              label="Preview appearance"
              value={typeof appearanceRow.value === "string" ? appearanceRow.value : "system"}
              options={[{ value: "system", label: "System", disabled: busy }, { value: "light", label: "Light", disabled: busy }, { value: "dark", label: "Dark", disabled: busy }]}
              onChange={(next) => saveValue(appearanceRow, next)}
            />
          </Row>
        ) : null}
        {prefs.status === "ready" && zoomRow ? (
          <Row title="Preview zoom" description="Zoom for new Browser tabs, from 0.25 to 3 times.">
            <ZoomInput value={zoomRow.value} resetTick={zoomResetTick} disabled={busy} onSave={(next) => saveValue(zoomRow, next)} />
          </Row>
        ) : null}
        <SearchEngineRows />
        <Row title="Open links in" description="Where web links inside chat messages open.">
          <Segmented label="Open links in" value={linkTarget} options={[{ value: "system", label: "System browser" }, { value: "in-app", label: "Browser panel" }]} onChange={(next) => setPrefs({ linkTarget: next })} />
        </Row>
        {prefs.status === "ready" && mac && macLinksRow ? (
          <Row title="Open links from other apps here" description="macOS links open in the Browser panel">
            <ToggleSwitch checked={macLinksRow.value === true} disabled={busy} label="Open links from other apps here" className="setting-toggle-bare" onChange={(checked) => saveValue(macLinksRow, checked)} />
          </Row>
        ) : null}
        <Row title="Float pages agents open" description="Float a page over the chat instead of replacing the panel">
          <ToggleSwitch checked={autoFloat} label="Float pages agents open" className="setting-toggle-bare" onChange={(checked) => setPrefs({ autoFloatPreview: checked })} />
        </Row>
        {prefs.status === "ready" && agentBrowserRow ? (
          <Row
            title="Let agents use the browser"
            description="Agents can open pages and click in the Browser panel"
            note={overrideSummary(agentBrowserRow)}
            actions={agentBrowserRow.overrides.length > 0 ? (
              <NativeButton size="sm" variant="ghost" disabled={busy} onClick={() => void commitEdit(agentBrowserRow, { op: "reset_overrides", project_ids: agentBrowserRow.overrides.map((entry) => entry.project_id) })}>
                Reset project overrides
              </NativeButton>
            ) : null}
          >
            <ToggleSwitch checked={agentBrowserRow.value === true} disabled={busy} label="Let agents use the browser" className="setting-toggle-bare" onChange={(checked) => saveValue(agentBrowserRow, checked)} />
          </Row>
        ) : null}
      </div>
      {prefs.status === "loading" ? <Loading label="Loading browser preferences" rows={2} /> : null}
      {prefs.status === "error" ? <ErrorState title="Couldn’t load browser preferences" failure={prefs.error} onRetry={prefs.reload} compact /> : null}
      {failedSave ? (
        <div className="plugins-save-error" role="alert">
          <span className="field-error">{failedSave.message}</span>
          {failedSave.canRetry ? <NativeButton size="sm" variant="ghost" disabled={busy} onClick={() => void commitEdit(rowOf(failedSave.key), failedSave.edit)}>Retry</NativeButton> : null}
          <NativeButton size="sm" variant="ghost" disabled={busy} onClick={() => { const key = failedSave.key; setFailedSave(null); if (key === "preview_zoom") setZoomResetTick((n) => n + 1); prefs.reload(); }}>
            {failedSave.canRetry ? "Revert" : "Reload"}
          </NativeButton>
        </div>
      ) : null}
    </section>
  );
}
