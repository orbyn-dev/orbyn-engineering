import { useEffect, useRef, useState, type ReactNode } from "react";
import type { JsonValue } from "../../../api/types";
import type { ScopedPreferenceRow } from "../../../generated/ScopedPreferenceRow";
import { isMacClient } from "../../../lib/platform";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { ErrorState, Loading } from "../../../product/ui/states";
import { ToggleSwitch } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { queryPreferences, updatePreferences } from "../api";
import { SearchEngineRows } from "./BrowserSearchEngineRows";

const ZOOM_MIN = 0.25;
const ZOOM_MAX = 3;

function Row({ title, description, children }: { title: string; description: string; children: ReactNode }) {
  return (
    <div className="setting-line">
      <div className="setting-line-text">
        <span className="setting-line-title">{title}</span>
        <span className="setting-line-desc">{description}</span>
      </div>
      <div className="setting-line-control">{children}</div>
    </div>
  );
}

function ZoomInput({ value, disabled, onSave }: { value: unknown; disabled: boolean; onSave(next: number): void }) {
  const stored = typeof value === "number" && Number.isFinite(value) ? value : undefined;
  const [draft, setDraft] = useState(stored !== undefined ? String(stored) : "");
  useEffect(() => { setDraft(stored !== undefined ? String(stored) : ""); }, [stored]);
  return (
    <span className="unit-field">
      <input
        type="number"
        min={ZOOM_MIN}
        max={ZOOM_MAX}
        step="any"
        aria-label="Preview zoom"
        disabled={disabled}
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={() => {
          const text = draft.trim();
          const typed = Number(text);
          if (text === "" || !Number.isFinite(typed)) {
            setDraft(stored !== undefined ? String(stored) : "");
            return;
          }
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
  const [saveError, setSaveError] = useState<string | null>(null);
  const pending = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);

  const rowOf = (key: string) => prefs.data?.rows.find((entry) => entry.key === key);
  const savePreference = async (row: ScopedPreferenceRow | undefined, value: JsonValue) => {
    if (!row || !prefs.data || pending.current) return;
    pending.current = true;
    setSavingKey(row.key);
    setSaveError(null);
    try {
      const changed = await updatePreferences({
        scope: {},
        membership_version: prefs.data.catalog.version,
        if_match: { [row.key]: row.revision },
        edits: { [row.key]: { op: "set", value } },
      });
      useUi.getState().bumpPreferencesRevision();
      if (mounted.current) {
        prefs.setData({
          ...prefs.data,
          catalog: changed.catalog,
          rows: prefs.data.rows.map((existing) => changed.rows.find((updated) => updated.key === existing.key) ?? existing),
        });
      }
    } catch (failure) {
      if (mounted.current) {
        const problem = toFailure(failure);
        setSaveError(problem.message);
        if (problem.status === 409) prefs.reload();
      }
    } finally {
      pending.current = false;
      if (mounted.current) setSavingKey(null);
    }
  };

  const appearanceRow = rowOf("preview_appearance");
  const zoomRow = rowOf("preview_zoom");
  const agentBrowserRow = rowOf("enable_agent_browser_access");
  const macLinksRow = rowOf("open_web_links_in_app");
  const busy = savingKey !== null || prefs.refreshing;

  return (
    <section className="plugins-detail-card" aria-label="Browser settings">
      <h2>Browser settings</h2>
      {prefs.status === "loading" ? (
        <Loading label="Loading browser settings" rows={3} />
      ) : prefs.status === "error" ? (
        <ErrorState title="Couldn’t load browser settings" failure={prefs.error} onRetry={prefs.reload} compact />
      ) : (
        <div className="setting-list">
          {appearanceRow ? (
            <Row title="Preview appearance" description="Appearance of new Browser tabs.">
              <Segmented
                label="Preview appearance"
                value={typeof appearanceRow.value === "string" ? appearanceRow.value : "system"}
                options={[{ value: "system", label: "System" }, { value: "light", label: "Light" }, { value: "dark", label: "Dark" }]}
                onChange={(next) => void savePreference(appearanceRow, next)}
              />
            </Row>
          ) : null}
          {zoomRow ? (
            <Row title="Preview zoom" description="Zoom for new Browser tabs, from 0.25 to 3 times.">
              <ZoomInput value={zoomRow.value} disabled={busy} onSave={(next) => void savePreference(zoomRow, next)} />
            </Row>
          ) : null}
          <SearchEngineRows />
          <Row title="Open links in" description="Where web links inside chat messages open.">
            <Segmented
              label="Open links in"
              value={linkTarget}
              options={[{ value: "system", label: "System browser" }, { value: "in-app", label: "Browser panel" }]}
              onChange={(next) => setPrefs({ linkTarget: next })}
            />
          </Row>
          {mac && macLinksRow ? (
            <Row title="Open links from other apps here" description="macOS links open in the Browser panel">
              <ToggleSwitch checked={macLinksRow.value === true} disabled={busy} label="Open links from other apps here" className="setting-toggle-bare" onChange={(checked) => void savePreference(macLinksRow, checked)} />
            </Row>
          ) : null}
          <Row title="Float pages agents open" description="Float a page over the chat instead of replacing the panel">
            <ToggleSwitch checked={autoFloat} label="Float pages agents open" className="setting-toggle-bare" onChange={(checked) => setPrefs({ autoFloatPreview: checked })} />
          </Row>
          {agentBrowserRow ? (
            <Row title="Let agents use the browser" description="Agents can open pages and click in the Browser panel">
              <ToggleSwitch checked={agentBrowserRow.value === true} disabled={busy} label="Let agents use the browser" className="setting-toggle-bare" onChange={(checked) => void savePreference(agentBrowserRow, checked)} />
            </Row>
          ) : null}
        </div>
      )}
      {saveError ? <p className="field-error" role="alert">{saveError}</p> : null}
    </section>
  );
}
