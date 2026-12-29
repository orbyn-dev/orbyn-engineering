import { useRef, useState } from "react";
import { Info, TriangleAlert } from "lucide-react";
import { ApiFailure } from "../../api/client";
import { Dialog } from "../../ui/Dialog";
import { NativeButton } from "../../ui/native";
import { libraryApi } from "./api";
import type { EnvSet } from "./contract";
import { plain } from "./model";

const FAILURE = new Map<string, string>([
  ["folder_untrusted", "This folder is not trusted yet. Trust it first, then apply the environment set."],
  ["desktop_required", "Applying an environment set needs the Orbyn desktop app."],
  ["keychain_unavailable", "There is no usable keychain on this computer yet, so values cannot be read."],
  ["keychain_blocked", "The keychain is locked or the prompt was cancelled. Unlock it, then try again."],
  ["keychain_access_denied", "macOS refused this build access to the saved value. Replace the value or allow Orbyn in Keychain Access, then try again."],
  ["not_found", "That environment set is gone. Reload the library."],
]);

/**
 * Confirmation dialog for applying an environment set to a new terminal session (frame `workflow-env-apply`).
 * Lists key names that will be set and any keys without saved values; secret values are never read or shown.
 */
export function ApplyEnvSetDialog({ set, threadId, onApplied, onClose }: {
  set: EnvSet;
  threadId: string;
  onApplied?: (terminalId: string) => void;
  onClose(): void;
}) {
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const pending = useRef(false);

  const presentKeys = set.status === "stored" ? set.keys.filter((key) => key.present).map((key) => key.name) : [];
  const missingKeys = set.status === "stored" ? set.keys.filter((key) => !key.present).map((key) => key.name) : set.keys.map((key) => key.name);
  const canApply = set.status === "stored" && presentKeys.length > 0 && !busy && done === null;

  const apply = async () => {
    if (pending.current || !canApply) return;
    pending.current = true;
    setBusy(true);
    setFailure(null);
    try {
      const answer = await libraryApi().applyEnvSet(set.id, { thread_id: threadId });
      onApplied?.(plain(answer.terminal_id, 60));
      setDone("Started a terminal with these variables. Their values are masked in its output.");
    } catch (error) {
      setFailure(error instanceof ApiFailure ? (FAILURE.get(error.code) ?? `Couldn’t apply the environment set. ${plain(error.message, 160)}`) : "Couldn’t apply the environment set. Something went wrong.");
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };

  return (
    <Dialog
      title={`Apply “${plain(set.name, 40)}” to a terminal`}
      busy={busy}
      onClose={onClose}
      className="lib-dialog"
      footer={<>
        <NativeButton variant="secondary" onClick={onClose} disabled={busy}>{done ? "Close" : "Cancel"}</NativeButton>
        {done ? null : <NativeButton variant="primary" busy={busy} disabled={!canApply} onClick={() => void apply()}>Apply</NativeButton>}
      </>}
    >
      <div className="lib-form">
        <div className="field">
          <span className="lib-label">Variables</span>
          {presentKeys.length > 0 ? (
            <p className="field-hint" data-testid="apply-present-keys">
              {presentKeys.length} of {set.keys.length} will be set: <code>{presentKeys.map((key) => plain(key, 80)).join(", ")}</code>
            </p>
          ) : (
            <p className="field-hint">None of the {set.keys.length} variables have a value on this computer.</p>
          )}
        </div>
        <div className="lib-apply-banner" role="note">
          <Info size={14} strokeWidth={1.5} aria-hidden />
          <span>Applies to a new thread terminal until closed. Values stay off disk and are masked in output when matched.</span>
        </div>
        {missingKeys.length > 0 ? (
          <div className="lib-apply-banner warn" role="note" data-testid="apply-missing-keys">
            <TriangleAlert size={14} strokeWidth={1.5} aria-hidden />
            <span>
              <strong>{missingKeys.length} {missingKeys.length === 1 ? "variable has" : "variables have"} no value here:</strong>{" "}
              <code>{missingKeys.map((key) => plain(key, 80)).join(", ")}</code>.{" "}
              {missingKeys.length === 1 ? "It" : "They"} will not be set.
            </span>
          </div>
        ) : null}
        {failure ? <p className="field-error" role="alert">{failure}</p> : null}
        {done ? <p className="lib-done" role="status">{done}</p> : null}
      </div>
    </Dialog>
  );
}
