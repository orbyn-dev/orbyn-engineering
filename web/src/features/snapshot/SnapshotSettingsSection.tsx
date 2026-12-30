import { useEffect, useId, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { Dialog } from "../../ui/Dialog";
import { NativeButton, ToggleSwitch } from "../../ui/native";
import { useUi } from "../../product/state/ui";
import { useSnapshot } from "./runtime";
import {
  BUILT_IN_EXCLUDED_APPS,
  MAX_EXCLUDED_APPS,
  excludedAppProblem,
  shortcutKeys,
  SHORTCUT_FALLBACK,
  type SnapShotShortcut,
  type SnapShotState,
} from "./types";

import "./snapshot.css";


const Row = ({ title, description, children }: { title: string; description: string; children: ReactNode }) => (
  <div className="setting-line">
    <div className="setting-line-text">
      <div className="setting-line-heading"><span className="setting-line-title">{title}</span></div>
      <span className="setting-line-desc">{description}</span>
    </div>
    <div className="setting-line-control">{children}</div>
  </div>
);

const Group = ({ title, ariaLabel, children }: { title?: ReactNode; ariaLabel?: string; children: ReactNode }) => (
  <section className="setting-group" aria-label={ariaLabel}>
    {title ? <h2>{title}</h2> : null}
    <div className="setting-list">{children}</div>
  </section>
);

const MODIFIER_KEYS = new Set(["Shift", "Control", "Alt", "Meta", "OS"]);

/** The physical key, so Shift+9 records 9 rather than its shifted glyph. */
const chordKey = (event: ReactKeyboardEvent<HTMLElement>): string => {
  const code = event.code;
  // WebKit can report Option+Space as a nonbreaking space.
  if (code === "Space" || event.key === "\u00a0") return " ";
  if (/^Key[A-Z]$/.test(code)) return code.slice(3).toLowerCase();
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^Numpad[0-9]$/.test(code)) return code.slice(6);
  return event.key.length === 1 ? event.key.toLowerCase() : event.key;
};

const Setup = ({ state, onOpen }: { state: SnapShotState; onOpen(): void }) => {
  const description = state.needs_setup === "screen_recording"
    ? state.platform === "macos"
      ? "Screen Recording is not allowed. Allow it in System Settings, then try a capture. On a local rebuild, remove (-) and re-add (+) Orbyn Engineering.app under Privacy & Security."
      : "Screen Recording is not allowed. Allow it in System Settings, then try a capture."
    : state.needs_setup === "accessibility"
      ? "Accessibility is not allowed. Captures still work without text."
      : state.platform === "windows"
        ? "Windows asks for no permission. Check the shortcut and try a capture."
        : "Screen Recording is allowed. Check the shortcut and try a capture.";
  return (
    <Row title="Set up" description={description}>
      <NativeButton size="sm" onClick={onOpen}>Set up Point and Chat…</NativeButton>
    </Row>
  );
};

/** Records one chord: at least one modifier, Escape cancels, the description says so. */
function ShortcutRecorder({ platform, onDone, onCancel }: { platform: SnapShotState["platform"]; onDone(shortcut: SnapShotShortcut): void; onCancel(): void }) {
  const [error, setError] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    ref.current?.focus();
  }, []);
  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onCancel();
      return;
    }
    if (event.key === "Tab" && !event.metaKey && !event.ctrlKey && !event.altKey) return;
    if (event.target !== event.currentTarget) return;
    event.preventDefault();
    event.stopPropagation();
    if (MODIFIER_KEYS.has(event.key)) return;
    // macOS reads Cmd as mod and Ctrl as ctrl; Windows reads Ctrl as mod.
    const mod = platform === "macos" ? event.metaKey : event.ctrlKey;
    const shift = event.shiftKey;
    const alt = event.altKey;
    const ctrl = platform === "macos" ? event.ctrlKey : false;
    if (!mod && !shift && !alt && !ctrl) {
      setError("Press the keys you want, with at least one modifier. Escape cancels.");
      return;
    }
    setError(null);
    onDone({ kind: "chord", key: chordKey(event), mod, shift, alt, ctrl });
  };
  const preview: SnapShotShortcut = { kind: "chord", key: "9", mod: true, shift: true, alt: false, ctrl: false };
  return (
    <div className="snapshot-recorder" role="group" aria-label="Shortcut recorder" tabIndex={0} ref={ref} onKeyDown={onKeyDown}>
      <span className="pb-keys rec">
        {shortcutKeys(preview, platform).map((key) => <kbd key={key.aria}>{key.label}</kbd>)}
      </span>
      <span className="snapshot-recorder-line">Press the new shortcut</span>
      <NativeButton size="sm" onClick={onCancel}>Cancel</NativeButton>
      {error ? <p className="snapshot-recorder-error" role="alert">{error}</p> : null}
    </div>
  );
}

function ExclusionDialog({ onClose }: { onClose(): void }) {
  const excluded = useUi((state) => state.snapshotExcludedApps);
  const setPrefs = useUi((state) => state.setPrefs);
  const [value, setValue] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const errorId = useId();
  const hintId = useId();
  const inputRef = useRef<HTMLInputElement>(null);
  const removeRefs = useRef<Map<string, HTMLButtonElement | null>>(new Map());
  const pendingFocusRef = useRef<string | "input" | null>(null);

  useEffect(() => {
    const target = pendingFocusRef.current;
    if (!target) return;
    pendingFocusRef.current = null;
    if (target === "input") {
      inputRef.current?.focus();
    } else {
      (removeRefs.current.get(target) ?? inputRef.current)?.focus();
    }
  }, [excluded]);

  const add = () => {
    const next = excludedAppProblem(value, excluded);
    if (next) {
      setProblem(next);
      return;
    }
    setPrefs({ snapshotExcludedApps: [...excluded, value.trim()] });
    setValue("");
    setProblem(null);
  };
  const remove = (id: string, index: number) => {
    const nextList = excluded.filter((entry) => entry !== id);
    const nextTarget = nextList[index] ?? nextList[index - 1] ?? null;
    pendingFocusRef.current = nextTarget ?? "input";
    setProblem(null);
    setPrefs({ snapshotExcludedApps: nextList });
  };
  return (
    <Dialog title="Apps to skip" onClose={onClose} footer={<NativeButton onClick={onClose}>Done</NativeButton>}>
      <p className="snapshot-excluded-intro">Point and Chat skips these apps. It says so and keeps nothing.</p>
      <ul className="snapshot-excluded-list">
        {BUILT_IN_EXCLUDED_APPS.map((name) => (
          <li key={name}>
            <span><b>{name}</b><small>Built in. Cannot be removed.</small></span>
            <span className="snapshot-excluded-badge" aria-hidden>Built in</span>
          </li>
        ))}
      </ul>
      <div className="snapshot-excluded-added">Added by you</div>
      {excluded.length === 0 ? <p className="snapshot-excluded-empty">No apps added.</p> : (
        <ul className="snapshot-excluded-list">
          {excluded.map((id, index) => (
            <li key={id}>
              <span><b>{id}</b><small>You can remove it.</small></span>
              <NativeButton
                ref={(node) => {
                  if (node) removeRefs.current.set(id, node);
                  else removeRefs.current.delete(id);
                }}
                size="sm"
                aria-label={`Remove ${id}`}
                onClick={() => remove(id, index)}
              >Remove</NativeButton>
            </li>
          ))}
        </ul>
      )}
      <div className="snapshot-excluded-field">
        <form className="snapshot-excluded-add" onSubmit={(event) => { event.preventDefault(); add(); }}>
          <input
            ref={inputRef}
            aria-label="App id"
            aria-invalid={problem ? true : undefined}
            aria-describedby={problem ? `${errorId} ${hintId}` : hintId}
            placeholder="App id"
            value={value}
            onChange={(event) => { setValue(event.target.value); setProblem(null); }}
          />
          <NativeButton type="submit">Add</NativeButton>
        </form>
        <p id={hintId} className="snapshot-excluded-hint">For example, com.example.app.</p>
      </div>
      {problem ? <p id={errorId} className="snapshot-excluded-error" role="alert">{problem}</p> : null}
      <p className="snapshot-excluded-count">{excluded.length} of {MAX_EXCLUDED_APPS} added. The built-in apps stay on the list.</p>
    </Dialog>
  );
}

/** Settings › General › Desktop app › Snap Shot (K49). Hidden entirely when the shell is absent or unsupported. */
export function SnapshotSettingsSection({ hideEnableRow = false }: { hideEnableRow?: boolean } = {}) {
  const status = useSnapshot((state) => state.status);
  const state = useSnapshot((state) => state.state);
  const enabled = useUi((user) => user.snapshotEnabled);
  const shortcut = useUi((user) => user.snapshotShortcut);
  const includeAccessibility = useUi((user) => user.snapshotIncludeAccessibility);
  const flash = useUi((user) => user.snapshotFlash);
  const excluded = useUi((user) => user.snapshotExcludedApps);
  const setPrefs = useUi((user) => user.setPrefs);
  const openSetup = useSnapshot((store) => store.openSetup);
  const setupAction = useSnapshot((store) => store.setupAction);
  const closeSetup = useSnapshot((store) => store.closeSetup);
  const [recording, setRecording] = useState(false);
  const [editingExclusions, setEditingExclusions] = useState(false);
  const changeShortcutRef = useRef<HTMLButtonElement>(null);
  const returnFocusToChangeRef = useRef(false);

  useEffect(() => {
    if (!enabled) setRecording(false);
  }, [enabled]);

  useEffect(() => {
    if (recording || !returnFocusToChangeRef.current) return;
    returnFocusToChangeRef.current = false;
    changeShortcutRef.current?.focus();
  }, [recording]);

  if (status !== "ready" || !state?.supported) return null;
  const mac = state.platform === "macos";
  const accessibilityMissing = includeAccessibility && !state.permissions.accessibility;
  const offDescription = `Off. Orbyn registers no shortcut and asks ${mac ? "macOS" : "Windows"} for nothing until you turn this on.`;

  const setEnabled = (next: boolean) => {
    setPrefs({ snapshotEnabled: next });
    if (next) {
      setRecording(false);
      openSetup(state.needs_setup === "accessibility" ? "accessibility" : "all");
    } else {
      closeSetup();
    }
  };
  const setAccessibility = (next: boolean) => {
    setPrefs({ snapshotIncludeAccessibility: next });
    if (next && !state.permissions.accessibility) openSetup("accessibility");
  };

  return (
    <Group
      title={hideEnableRow ? undefined : "Point and Chat"}
      ariaLabel={hideEnableRow ? (enabled ? "Point and Chat settings" : "Point and Chat status") : undefined}
    >
      {hideEnableRow ? (
        !enabled ? (
          <div className="setting-line">
            <div className="setting-line-text">
              <span className="setting-line-desc">{offDescription}</span>
            </div>
          </div>
        ) : null
      ) : (
        <div className="setting-line">
          <ToggleSwitch
            className="snapshot-toggle-row"
            label="Point and Chat"
            description={enabled
              ? "Click a window or drag around an area. Your selection goes into a draft."
              : offDescription}
            checked={enabled}
            onChange={setEnabled}
          />
        </div>
      )}

      {enabled ? (
        <>
          {recording ? (
            <Row title="Shortcut" description="Press the keys you want, with at least one modifier. Escape cancels.">
              <ShortcutRecorder
                platform={state.platform}
                onDone={(next) => {
                  returnFocusToChangeRef.current = true;
                  setPrefs({ snapshotShortcut: next });
                  setRecording(false);
                }}
                onCancel={() => {
                  returnFocusToChangeRef.current = true;
                  setRecording(false);
                }}
              />
            </Row>
          ) : (
            <Row title="Shortcut" description={state.shortcut_registered
              ? "Press it in any app to capture. At least one modifier key."
              : "Choose another shortcut or try again."}>
              <span className="pb-keys">
                {shortcutKeys(shortcut, state.platform).map((key) => <kbd key={key.aria}>{key.label}</kbd>)}
              </span>
              {!state.shortcut_registered ? <NativeButton size="sm" onClick={() => void setupAction("retry_shortcut")}>Try again</NativeButton> : null}
              <NativeButton ref={changeShortcutRef} variant="ghost" size="sm" onClick={() => setRecording(true)}>Change</NativeButton>
            </Row>
          )}
          {!state.shortcut_registered ? (
            <p className="banner snapshot-error">
              <b>{state.shortcut_message ?? "The shortcut is not registered."}</b>{" "}
              {SHORTCUT_FALLBACK}
            </p>
          ) : null}

          <div className="setting-line">
            <ToggleSwitch
              className="snapshot-toggle-row"
              label="Include accessibility text"
              description={mac
                ? "Also read the window's text and attach it. Off by default: it sends what is in another app's window. Needs Accessibility."
                : "Unavailable on Windows. Captures carry the image only."}
              checked={mac && includeAccessibility}
              disabled={!mac}
              onChange={setAccessibility}
            />
          </div>
          {accessibilityMissing ? (
            <p className="banner snapshot-warn">
              Accessibility is not allowed for Orbyn, so no text is read. Captures still work without it. Turn
              Orbyn on under System Settings › Privacy & Security › Accessibility; Orbyn never grants it itself.
            </p>
          ) : null}

          <div className="setting-line">
            <ToggleSwitch
              className="snapshot-toggle-row"
              label="Flash"
              description="Flash the screen once when a window is captured."
              checked={flash}
              onChange={(checked) => setPrefs({ snapshotFlash: checked })}
            />
          </div>
          <Row title="Apps to skip" description="Orbyn and password managers are skipped. Add other apps here.">
            <span className="snapshot-added-count">{excluded.length === 0 ? "None added" : `${excluded.length} added`}</span>
            <NativeButton variant="ghost" size="sm" onClick={() => setEditingExclusions(true)}>Edit list…</NativeButton>
          </Row>
          <Setup state={state} onOpen={() => openSetup("all")} />
        </>
      ) : null}

      {editingExclusions ? <ExclusionDialog onClose={() => setEditingExclusions(false)} /> : null}
    </Group>
  );
}
