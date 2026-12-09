import { Check, TriangleAlert } from "lucide-react";
import { useId, useLayoutEffect, useRef, useState } from "react";
import { toFailure } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { resetAppData } from "../api";
import { SettingGroup } from "../rows/SettingRow";
import { settingsLabel } from "../settingsSearch";
import "./ResetAppGroup.css";

/** Session keys needed to stay authenticated with the local desktop daemon across reload (`api/token.ts`). */
const PRESERVED_SESSION_KEYS = ["orbyn.token"] as const;

function defaultAfterReset() {
  window.location.hash = "#/welcome";
  window.location.reload();
}

export function ResetAppGroup({ onAfterReset }: { onAfterReset?: () => void } = {}) {
  const [open, setOpen] = useState(false);
  const [confirmText, setConfirmText] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inputId = useId();
  const pending = useRef(false);
  const mounted = useRef(true);

  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const closeModal = () => {
    if (submitting) return;
    setOpen(false);
    setConfirmText("");
    setError(null);
  };

  const canSubmit = confirmText === "RESET" && !submitting;

  const handleReset = async () => {
    if (pending.current || !canSubmit) return;
    pending.current = true;
    setSubmitting(true);
    setError(null);
    try {
      await resetAppData("RESET");
      try {
        window.localStorage.clear();
      } catch {
        // Storage may be unavailable in restricted contexts.
      }
      try {
        const preserved: [string, string][] = [];
        for (const key of PRESERVED_SESSION_KEYS) {
          const value = window.sessionStorage.getItem(key);
          if (value !== null) preserved.push([key, value]);
        }
        window.sessionStorage.clear();
        for (const [key, value] of preserved) {
          window.sessionStorage.setItem(key, value);
        }
      } catch {
        // Storage may be unavailable in restricted contexts.
      }
      (onAfterReset ?? defaultAfterReset)();
    } catch (failure) {
      if (mounted.current) {
        setError(toFailure(failure).message);
        setSubmitting(false);
      }
    } finally {
      pending.current = false;
    }
  };

  return (
    <SettingGroup title="Danger zone">
      <div className="reset-app-card" id="maintenance-reset-app-data" tabIndex={-1}>
        <div className="reset-app-card-text">
          <span className="reset-app-card-title">{settingsLabel("maintenance-reset-app-data")}</span>
          <span className="reset-app-card-desc">
            Erase local threads, Crew teams, saved settings, and cached app data on this computer. Your Git repositories and files on disk are never touched.
          </span>
        </div>
        <Button tone="danger" small className="reset-app-trigger" onClick={() => setOpen(true)}>
          Reset app data…
        </Button>
      </div>
      {open ? (
        <Dialog
          className="reset-app-dialog"
          showClose
          title={
            <span className="reset-app-title">
              <TriangleAlert size={18} className="reset-app-title-icon" aria-hidden />
              <span>Reset all Orbyn app data?</span>
            </span>
          }
          onClose={closeModal}
          busy={submitting}
          footer={
            <>
              <Button onClick={closeModal} disabled={submitting} data-dialog-focus>
                Cancel
              </Button>
              <Button
                tone="danger"
                busy={submitting}
                disabled={!canSubmit}
                onClick={() => void handleReset()}
              >
                {submitting ? "Resetting…" : "Reset app data"}
              </Button>
            </>
          }
        >
          <div className="reset-app-callouts">
            <div className="reset-app-callout reset-app-callout-danger">
              <strong className="reset-app-callout-title">Erased from this computer</strong>
              <ul className="reset-app-list">
                <li>Local threads and chat history</li>
                <li>Crew teams, bot sessions, and task history</li>
                <li>Saved settings and cached app data</li>
              </ul>
            </div>
            <div className="reset-app-callout">
              <strong className="reset-app-callout-title">
                <Check size={14} className="reset-app-callout-icon" aria-hidden />
                <span>Never touched</span>
              </strong>
              <ul className="reset-app-list">
                <li>Your Git repositories, branches, and files on disk</li>
                <li>Installed AI providers and system sign-ins</li>
              </ul>
            </div>
          </div>
          <div className="reset-app-confirm">
            <label className="reset-app-confirm-label" htmlFor={inputId}>
              Type RESET to confirm
            </label>
            <input
              id={inputId}
              className="dialog-field reset-app-input"
              type="text"
              autoComplete="off"
              spellCheck={false}
              placeholder="RESET"
              value={confirmText}
              disabled={submitting}
              onChange={(event) => {
                setConfirmText(event.target.value);
                if (error) setError(null);
              }}
            />
          </div>
          {error ? (
            <p className="field-error" role="alert">
              {error}
            </p>
          ) : null}
        </Dialog>
      ) : null}
    </SettingGroup>
  );
}
