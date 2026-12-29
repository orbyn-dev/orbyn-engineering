import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { useUi } from "../../product/state/ui";
import { Button } from "../../ui/controls";
import { useQuickLauncher } from "./runtime";
import {
  DEFAULT_QUICK_LAUNCHER_SHORTCUT,
  QUICK_LAUNCHER_CONFLICT_SETTINGS_COPY,
  quickLauncherShortcutKeys,
  type LauncherChord,
  type LauncherPlatform,
} from "./types";
import "./launcher.css";

const MODIFIER_KEYS = new Set(["Shift", "Control", "Alt", "Meta", "OS"]);

const chordKey = (event: ReactKeyboardEvent<HTMLElement>): string => {
  const code = event.code;
  if (/^Key[A-Z]$/.test(code)) return code.slice(3).toLowerCase();
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^Numpad[0-9]$/.test(code)) return code.slice(6);
  if (code === "Space" || event.key === " ") return " ";
  return event.key.length === 1 ? event.key.toLowerCase() : event.key;
};

function ShortcutRecorder({
  platform,
  onDone,
  onCancel,
}: {
  platform: LauncherPlatform;
  onDone(shortcut: LauncherChord): void;
  onCancel(): void;
}) {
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
    const hasChordModifier = event.metaKey || event.ctrlKey || event.altKey;
    if (event.key === "Tab" && !hasChordModifier) {
      return;
    }
    const targetButton = event.target instanceof HTMLElement ? event.target.closest("button") : null;
    if (
      targetButton
      && !hasChordModifier
      && (event.key === "Enter" || event.key === " " || event.code === "Space")
    ) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (MODIFIER_KEYS.has(event.key)) return;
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

  return (
    <div className="ql-recorder" role="group" aria-label="Quick launcher shortcut recorder" tabIndex={0} ref={ref} onKeyDown={onKeyDown}>
      <span className="ql-keys">
        {quickLauncherShortcutKeys(DEFAULT_QUICK_LAUNCHER_SHORTCUT, platform).map((key) => (
          <kbd key={key.aria}>{key.label}</kbd>
        ))}
      </span>
      <span className="ql-recorder-hint">Press the new shortcut</span>
      <Button small onClick={onCancel}>Cancel</Button>
      {error ? <p className="ql-recorder-error" role="alert">{error}</p> : null}
    </div>
  );
}

const Row = ({
  settingId,
  title,
  description,
  children,
}: {
  settingId?: string;
  title: string;
  description: string;
  children: ReactNode;
}) => (
  <div className="setting-line" id={settingId} tabIndex={settingId ? -1 : undefined}>
    <div className="setting-line-text">
      <div className="setting-line-heading"><span className="setting-line-title">{title}</span></div>
      <span className="setting-line-desc">{description}</span>
    </div>
    <div className="setting-line-control">{children}</div>
  </div>
);

/**
 * Settings › General › Quick launcher (Pass 514 `quick-launcher-shortcut-failed`).
 * Hidden when the desktop shell is absent or unsupported.
 */
export function QuickLauncherSettingsSection() {
  const status = useQuickLauncher((state) => state.status);
  const state = useQuickLauncher((state) => state.state);
  const errorMessage = useQuickLauncher((state) => state.errorMessage);
  const retryShortcut = useQuickLauncher((state) => state.retryShortcut);
  const shortcut = useUi((user) => user.quickLauncherShortcut);
  const setPrefs = useUi((user) => user.setPrefs);
  const [recording, setRecording] = useState(false);
  const changeButtonRef = useRef<HTMLButtonElement>(null);
  const restoreFocusRef = useRef(false);

  useEffect(() => {
    if (!recording && restoreFocusRef.current) {
      restoreFocusRef.current = false;
      changeButtonRef.current?.focus();
    }
  }, [recording]);

  if (status !== "ready" || !state?.supported) return null;

  const stopRecording = () => {
    restoreFocusRef.current = true;
    setRecording(false);
  };

  return (
    <section className="setting-group">
      <h2>
        <span>Quick launcher</span>
      </h2>
      <div className="setting-list">
        {recording ? (
          <Row
            settingId="keybindings-quick-launcher"
            title="Shortcut"
            description="Press the keys you want, with at least one modifier. Escape cancels."
          >
            <ShortcutRecorder
              platform={state.platform}
              onDone={(next) => {
                setPrefs({ quickLauncherShortcut: next });
                stopRecording();
              }}
              onCancel={stopRecording}
            />
          </Row>
        ) : (
          <Row
            settingId="keybindings-quick-launcher"
            title="Shortcut"
            description="Open the quick launcher from any app."
          >
            <span className="ql-keys">
              {quickLauncherShortcutKeys(shortcut, state.platform).map((key) => (
                <kbd key={key.aria}>{key.label}</kbd>
              ))}
            </span>
            {!state.shortcut_registered ? (
              <Button small onClick={() => void retryShortcut()}>Try again</Button>
            ) : null}
            <Button ref={changeButtonRef} small tone="quiet" onClick={() => setRecording(true)}>Change</Button>
          </Row>
        )}
      </div>
      {errorMessage ? (
        <p className="ql-recorder-error" role="alert">{errorMessage}</p>
      ) : null}
      {!state.shortcut_registered ? (
        <div className="ql-warn-banner" role="alert">
          <span>{state.shortcut_message ?? QUICK_LAUNCHER_CONFLICT_SETTINGS_COPY}</span>
        </div>
      ) : null}
    </section>
  );
}
