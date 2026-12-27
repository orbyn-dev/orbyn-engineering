/** Config prior-version snapshot: metadata box, Restore confirmation, hook and the copy for its success/refusal notices. */
import { useState } from "react";
import type { ConfigPreviousVersion } from "../../../../../generated/ConfigPreviousVersion";
import type { ProviderConfigApplyResult } from "../../../../../generated/ProviderConfigApplyResult";
import { NativeButton } from "../../../../../ui/native";
import { ConfirmDialog } from "../../../../../ui/Dialog";
import { toFailure } from "../../../../../lib/useAsync";
import { api, ApiFailure } from "../../../api";
import type { ProviderConfigView } from "../../../../../generated/ProviderConfigView";
import type { ConfigNotice } from "./providerConfigParts";

/** Local 24-hour HH:MM for an RFC 3339 snapshot time; "unknown time" when it cannot be read. */
export function snapshotClock(writtenAt: string): string {
  const at = new Date(writtenAt);
  if (Number.isNaN(at.getTime())) return "unknown time";
  return at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
}

/** First four and last four hex characters, as the design frames show `7c1e…9a2d`. */
export function shortSha(sha256: string): string {
  return sha256.length > 9 ? `${sha256.slice(0, 4)}…${sha256.slice(-4)}` : sha256;
}

export function snapshotFact(previous: ConfigPreviousVersion): string {
  return `Snapshot written ${snapshotClock(previous.written_at)} · sha256:${shortSha(previous.sha256)} · restores over generation ${previous.generation}`;
}

export function priorVersionFact(previous: ConfigPreviousVersion | undefined, options: { supported: boolean; conflict?: boolean }): string {
  if (!options.supported) return "No snapshot · Orbyn never edits an unsupported profile";
  if (previous) return snapshotFact(previous);
  return options.conflict ? "No snapshot · the profile changed outside Orbyn" : "No snapshot · nothing to restore";
}

export function restoreFact(previous: ConfigPreviousVersion | undefined, supported: boolean, editing: boolean): string {
  if (!supported) return "Not offered · provider profile is not edited";
  if (!previous) return "Not available · no snapshot";
  return editing
    ? `Requires confirmation on this device · snapshot from ${snapshotClock(previous.written_at)}`
    : "Available on this device · choose Edit supported profile";
}

/** The Previous version box. Conflict states pass `showAction={false}` and keep the single Restore button in the conflict row. */
export function PreviousVersionBox({ previous, title = "Previous version · snapshot available", showAction = true, busy, onRestore }: {
  previous: ConfigPreviousVersion;
  title?: string;
  showAction?: boolean;
  busy: boolean;
  onRestore?(): void;
}) {
  const time = snapshotClock(previous.written_at);
  return (
    <div className="pw-box">
      <b>{title}</b>
      <p>
        One private snapshot per profile: the exact file Orbyn replaced in the last successful write or reset, including comments and unknown
        fields. <b>Written {time}</b> · <b>sha256 {shortSha(previous.sha256)}</b>. Kept for <b>7 days</b>; ignored after that and replaced
        by the next successful write. Restore always asks for your confirmation on this device, re-reads the profile, validates the snapshot,
        and writes atomically. If the file changed meanwhile, a key became locked, or the snapshot expired or cannot be read, nothing is
        written. A successful restore removes the snapshot; it never runs automatically.
      </p>
      {showAction && onRestore ? (
        <div className="pw-controls">
          <NativeButton size="sm" data-config-restore disabled={busy} onClick={onRestore}>Restore previous version</NativeButton>
          <span className="pw-muted">Asks for confirmation ({time}) · kept for 7 days on this device</span>
        </div>
      ) : null}
    </div>
  );
}

/** Explicit confirmation naming the snapshot time; confirming is the only thing that sends the restore request. */
export function RestoreConfirmDialog({ previous, fileLabel, expectedGeneration, onConfirm, onClose }: {
  previous: ConfigPreviousVersion;
  fileLabel: string;
  expectedGeneration: string;
  onConfirm(): Promise<void>;
  onClose(): void;
}) {
  const time = snapshotClock(previous.written_at);
  return (
    <ConfirmDialog
      title={`Restore the version from ${time}?`}
      confirmLabel="Restore version"
      tone="danger"
      onClose={onClose}
      onConfirm={onConfirm}
    >
      <p>
        The current profile ({fileLabel}) will be replaced by the snapshot taken at {time} (sha256 {shortSha(previous.sha256)}). The snapshot
        is removed after a successful restore; a stale generation is refused without writing anything. Comments and unknown fields in the
        snapshot are restored exactly.
      </p>
      <p>Restore checks that the file still matches version {expectedGeneration} before writing. Nothing runs automatically.</p>
    </ConfirmDialog>
  );
}

/** Post-write confirmation copy aligned with the updated snapshot state (`result.config.previous`). */
export function writeSuccessText(result: ProviderConfigApplyResult): string {
  if (result.unchanged) {
    return "The profile already had these values; nothing was written.";
  }
  const prior = result.prior_generation ? ` Prior generation: ${result.prior_generation}.` : "";
  if (result.config.previous) {
    return `The profile was updated atomically.${prior} A previous-version snapshot was saved; use Restore previous version below to undo this write.`;
  }
  if (result.prior_generation) {
    return `The profile was updated atomically.${prior} No previous-version snapshot is available to restore.`;
  }
  return "The profile was updated atomically. Comments and unknown fields were preserved.";
}

/** Successful restore: restored/prior generations, changes count, snapshot consumed. */
export function restoreSuccessNotice(previous: ConfigPreviousVersion, result: ProviderConfigApplyResult, expectedGeneration: string): ConfigNotice {
  const time = snapshotClock(previous.written_at);
  const prior = result.prior_generation ?? expectedGeneration;
  const restored = result.config.generation ?? "not reported";
  const changes = result.changes.length;
  const mcp = result.mcp_changes ?? [];
  const added = mcp.filter((entry) => entry.action === "add").length;
  const removed = mcp.filter((entry) => entry.action === "remove").length;
  const transportChanged = mcp.filter((entry) => entry.action === "update").length;
  const mcpLine = mcp.length > 0 ? ` MCP servers changed: +${added} / −${removed} / transport changed ${transportChanged}.` : "";
  const changeLine = changes === 0
    ? `The restored profile matched the current managed values.${mcpLine}`
    : `${changes} managed key${changes === 1 ? "" : "s"} changed back to the snapshot.${mcpLine}`;
  return {
    tone: "ok",
    title: `Restored the version from ${time}`,
    text: `The previous profile version was restored atomically. Prior generation: ${prior}. Restored generation: ${restored}. ${changeLine} The snapshot was removed after the restore; comments and unknown fields were restored exactly. Nothing else changed.`,
  };
}

/** The Restore action's state and request flow: confirm, POST with the loaded generation, reload readback, refresh metadata on refusals. */
export function useConfigRestore({ target, view, config, clearCommitted, setNotice, setBusy }: {
  target: string;
  view: ProviderConfigView | null;
  config: { setData(view: ProviderConfigView): void };
  clearCommitted(): void;
  setNotice(notice: ConfigNotice | null): void;
  setBusy(busy: "restore" | null): void;
}) {
  const [confirmRestore, setConfirmRestore] = useState<ConfigPreviousVersion | null>(null);
  const refresh = async (): Promise<void> => {
    try {
      config.setData(await api.providerConfig(target));
    } catch {
      // The notice already says what happened; the last loaded view stays visible.
    }
  };
  const runRestore = async (previous: ConfigPreviousVersion): Promise<void> => {
    if (!view) return;
    setBusy("restore");
    setNotice(null);
    const expected = view.generation ?? previous.generation;
    try {
      const result = await api.restoreProviderConfig(target, { expected_generation: expected });
      config.setData(result.config);
      await refresh();
      clearCommitted();
      setConfirmRestore(null);
      setNotice(restoreSuccessNotice(previous, result, expected));
    } catch (failure) {
      const apiFailure = failure instanceof ApiFailure ? failure : toFailure(failure);
      setNotice({ tone: "alert", title: "Restore wasn’t applied", text: restoreFailureText(apiFailure, expected) });
      if (apiFailure.code === "no_previous_version" || apiFailure.code === "previous_unreadable" || apiFailure.code === "unsupported") {
        // A consumed, expired or unreadable snapshot is no longer offered even if the readback fails.
        const cleared = { ...view };
        delete cleared.previous;
        config.setData(cleared);
      }
      await refresh();
    } finally {
      setBusy(null);
    }
  };
  return { confirmRestore, setConfirmRestore, runRestore };
}

/** Refusal copy. The caller re-reads the config view and keeps the unsent draft/preview on a stale conflict. */
export function restoreFailureText(failure: ApiFailure, expectedGeneration: string): string {
  const message = failure.message || "The previous version could not be restored.";
  switch (failure.code) {
    case "config_conflict":
      return `${message} Nothing was written; your unsent draft and preview are kept. The profile and snapshot were re-read; review the current values before trying again.`;
    case "config_locked":
    case "config_locks_unknown":
      return `${message} Nothing was written; the snapshot is kept. The profile was re-read.`;
    case "no_previous_version":
      return `${message} Nothing was written; the snapshot is no longer offered.`;
    case "previous_unreadable":
      return `${message} Nothing was written; the snapshot was removed.`;
    case "unsupported":
      return `${message} No restore was attempted.`;
    default:
      return expectedGeneration === ""
        ? `${message} Nothing was written.`
        : `${message} Nothing was written; the profile was re-read.`;
  }
}
