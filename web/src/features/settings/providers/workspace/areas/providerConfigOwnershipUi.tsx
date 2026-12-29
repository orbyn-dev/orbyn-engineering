/** Round-22 B2: Codex Config ownership callouts, notes, facts and edit box; keeps providerConfigArea under the structure cap. */
import type { ProviderConfigView } from "../../../../../generated/ProviderConfigView";
import { NativeButton } from "../../../../../ui/native";
import { Callout } from "../providerReadinessUi";
import { initialFor, resetBlockedReasonOf, type ConfigOwnershipCopy } from "./providerConfigParts";
import { priorVersionFact, restoreFact } from "./providerConfigRestore";

const lockTitleOf = (own: ConfigOwnershipCopy): string => own.lockedKeys.length === 1
  ? `${own.lockedKeys[0]!.lockedBy} lock one key`
  : `${own.lockedKeys[0]?.lockedBy ?? "Admin requirements"} lock ${own.lockedKeys.length} keys`;

const managedDefaultsFact = (note: string): string => {
  const plain = note.replace(/^.*?(?:set new-thread defaults|sets managed defaults): /, "");
  return plain.replace(/; explicit profile values override them, so these keys stay editable\.?$/, " — explicit profile values override them; these keys stay editable");
};

const readOnlySummaryReason = (own: ConfigOwnershipCopy): string => (
  own.sharedFallback ? "shared config fallback" : own.locksUnknown ? "admin requirements unreadable" : "edits blocked"
);

/** Summary-strip label for Config editing; names the blocking reason instead of promising preview when read-only. */
export function configEditingSummary(supported: boolean, own: ConfigOwnershipCopy): string {
  if (!supported) return "Unsupported · provider's own configuration";
  if (own.readOnly) return `Read-only · ${readOnlySummaryReason(own)}`;
  return "Supported profile · preview and validate available";
}

/** Facts for a Codex ownership state: honest shared/isolated/read-only/locks/admin-defaults readings. */
export function ownershipFacts(view: ProviderConfigView, own: ConfigOwnershipCopy, editing: boolean, lockedList: string, base: readonly (readonly [string, string])[]): [string, string][] {
  const facts: [string, string][] = base.map(([label, value]) => [label, value]);
  if (own.relevant) {
    const lockedLabels = new Set(own.lockedKeys.map((entry) => entry.key));
    const editableLabels = view.managed_keys.filter((entry) => entry.editable && !lockedLabels.has(entry.key)).map((entry) => entry.label.toLowerCase());
    const locks = own.locksUnknown
      ? "Unknown — admin requirements exist but could not be read"
      : own.lockedKeys.length > 0
        ? `${own.lockedKeys[0]!.lockedBy} lock ${lockedList}${editableLabels.length > 0 ? `; ${editableLabels.join(", ")} ${editableLabels.length === 1 ? "stays" : "stay"} editable` : ""}`
        : own.sharedFallback ? "None reported" : own.readOnly ? "Unknown — edits are refused in this view" : "None reported";
    facts.push(
      ["Shared config", own.shared === true ? (own.sharedFallback ? "Yes — this is the shared Codex config" : "Yes — used by Codex connections without an isolated home") : own.shared === false ? "No — this connection has its own isolated Codex home" : "Not reported by the service"],
      ["Isolated home", own.isolatedNote !== null ? "Yes — edits here do not change the shared Codex config" : own.shared === true ? (own.sharedFallback ? "No — this connection's own Codex home could not be isolated" : "No — this connection uses the shared Codex config") : "Not reported by the service"],
      ["Locks", locks],
      ["Read-only", own.readOnly ? "Yes — edits are refused; all managed keys are non-editable" : "No — unlocked managed keys can be edited; locked keys are never written"],
    );
    if (own.sharedFallback) {
      facts.push(["Edits", "Blocked — read-only shared config; nothing is written"]);
    } else if (own.readOnly) {
      facts.push(["Edits", own.locksUnknown ? "Blocked — admin requirements could not be read; nothing is written" : "Blocked — read-only config; nothing is written"]);
      if (own.locksUnknown) facts.push(["Admin defaults", "Not applied while admin requirements are unreadable"]);
    } else if (own.managedDefaultsNotes.length > 0) {
      facts.push(["Admin defaults", managedDefaultsFact(own.managedDefaultsNotes[0]!)]);
    } else if (own.noLocalNotes.length > 0 && own.isolatedNote !== null) {
      facts.push(["Admin defaults", own.noLocalNotes[0]!]);
    }
  } else {
    facts.push(["Locks", view.locks_unknown ? "Managed policy settings exist but could not be read; edits are refused" : view.values.some((value) => value.locked_value !== undefined) ? view.values.filter((value) => value.locked_value !== undefined).map((value) => value.key).join(", ") + " · managed policy" : "None reported"]);
  }
  facts.push(
    ["Overrides", view.active_profile ? `Active profile ${view.active_profile} overrides base values` : "None reported"],
    ["Compatibility", !view.supported
      ? "Unsupported profile · provider's own configuration"
      : own.readOnly
        ? `Supported ${view.format?.toUpperCase() ?? "profile"} · read-only (${readOnlySummaryReason(own)})`
        : `Supported ${view.format?.toUpperCase() ?? "profile"} · preview and validate available`],
    ["Prior version", priorVersionFact(view.previous, { supported: view.supported })],
    ["Restore", restoreFact(view.previous, view.supported, editing)],
  );
  return facts;
}

/** Shared warning / read-only alerts / isolated and per-key lock callouts. */
export function ConfigOwnershipCallouts({ own }: { own: ConfigOwnershipCopy }) {
  return (
    <>
      {own.sharedFallback ? (
        <div className="pw-ownership-readonly pw-ownership-fallback" data-ownership-warning="fallback">
          <Callout title="Shared fallback · read-only" tone="alert" role="alert">
            <p data-read-only-reason>{own.readOnlyReason}</p>
          </Callout>
        </div>
      ) : (
        <>
          {own.sharedWarning ? (
            <div className="pw-ownership-shared" data-ownership-warning="shared">
              <Callout title="Shared Codex config" tone="warn" role="note">
                <p>{own.sharedWarning}</p>
              </Callout>
            </div>
          ) : null}
          {own.readOnly ? (
            <div className="pw-ownership-readonly" data-read-only-reason>
              <Callout title={own.locksUnknown ? "Codex admin requirements could not be read" : "Read-only · edits refused"} tone="alert" role="alert">
                <p>{own.readOnlyReason}</p>
              </Callout>
            </div>
          ) : null}
        </>
      )}
      {own.isolatedNote !== null ? (
        <div className="pw-ownership-isolated" data-ownership-isolated data-config-note="isolated">
          <Callout title="Isolated Codex home" tone="ok" role="note">
            <p>{own.isolatedNote}</p>
          </Callout>
        </div>
      ) : null}
      {own.lockedKeys.length > 0 ? (
        <div className="pw-ownership-lock" data-ownership-lock>
          <Callout title={lockTitleOf(own)} tone="warn" role="note">
            <p>{own.lockedKeys.map((entry) => entry.reason).join(" ")}</p>
          </Callout>
        </div>
      ) : null}
    </>
  );
}

/** Managed-defaults, no-local-file, cloud/MDM and remaining notes; legacy views keep the plain note list. */
export function ConfigOwnershipNotes({ own, viewNotes }: { own: ConfigOwnershipCopy; viewNotes?: readonly string[] }) {
  if (!own.relevant) return viewNotes && viewNotes.length > 0 ? <ul className="pw-key-list">{viewNotes.map((note) => <li key={note}>{note}</li>)}</ul> : null;
  return (
    <>
      {own.managedDefaultsNotes.length > 0 ? (
        <div className="pw-ownership-note" data-config-note="managed-defaults">
          <Callout title="Admin managed defaults are not locks" tone="info"><p>{own.managedDefaultsNotes.join(" ")}</p></Callout>
        </div>
      ) : null}
      {own.noLocalNotes.length > 0 ? (
        <div className="pw-ownership-note" data-config-note="no-local-file">
          <Callout title="No local admin file" tone="info"><p>{own.noLocalNotes.join(" ")}</p></Callout>
        </div>
      ) : null}
      {own.cloudNotes.length > 0 ? (
        <div className="pw-ownership-note" data-config-note="mdm">
          <Callout title="Cloud-managed or macOS MDM requirements" tone="info"><p>{own.cloudNotes.join(" ")}</p></Callout>
        </div>
      ) : null}
      {own.otherNotes.length > 0 ? <ul className="pw-key-list" data-config-note="other">{own.otherNotes.map((note) => <li key={note}>{note}</li>)}</ul> : null}
    </>
  );
}

/** Edit/read-only managed-key box: disabled inputs and no save controls when read-only. */
export function ConfigOwnershipEditBox({
  view, own, readOnly, fileLabel, drafts, busy, pendingCount, mcpPendingCount, mcpBlocked, errors, onDraft, onPreview, onReset,
}: {
  view: ProviderConfigView;
  own: ConfigOwnershipCopy;
  readOnly: boolean;
  fileLabel: string;
  drafts: Record<string, string>;
  busy: string | null;
  pendingCount: number;
  mcpPendingCount?: number;
  mcpBlocked?: boolean;
  errors: Record<string, string>;
  onDraft(key: string, value: string): void;
  onPreview(): void;
  onReset(): void;
}) {
  const invalid = Object.keys(errors).length > 0;
  const mcpPending = mcpPendingCount ?? 0;
  const noPending = pendingCount === 0 && mcpPending === 0;
  const resetBlockedReason = readOnly ? null : resetBlockedReasonOf(view);
  return (
    <>
      <h3 className="pw-h">{readOnly ? "Managed keys" : "Edit managed keys"}</h3>
      <div className="pw-box">
        <b>{fileLabel}</b>
        <p>
          {readOnly
            ? `Read-only here: every managed key is non-editable in this view${own.locksUnknown ? " while admin requirements are unreadable" : ""}.`
            : "Only Orbyn-managed keys are shown; other keys and comments stay untouched, and clearing a value removes it from the profile."}
        </p>
        <div className="pw-config-fields">
          {view.managed_keys.map((entry) => {
            const value = view.values.find((candidate) => candidate.key === entry.key);
            const locked = !entry.editable || value?.locked_value !== undefined || value?.locked_by !== undefined;
            const lockedKey = own.lockedKeys.find((candidate) => candidate.key === entry.key);
            const id = `pw-config-${entry.key.replace(/[^a-z0-9]/gi, "-")}`;
            const current = value ? initialFor(value) : "";
            const inputValue = drafts[entry.key] ?? current;
            const allowed = entry.allowed ?? [];
            const isClosed = allowed.length > 0;
            const error = errors[entry.key];
            const displayValue = locked ? (value?.locked_value ?? inputValue) : inputValue;
            const options = isClosed ? Array.from(new Set(["", ...allowed, ...(displayValue !== "" && !allowed.includes(displayValue) ? [displayValue] : [])])) : [];
            return (
              <div className="pw-field" key={entry.key} data-config-key={entry.key} data-config-control={isClosed ? "select" : "input"} data-editable={!readOnly && entry.editable && !locked ? "true" : "false"} data-locked-by={value?.locked_by ?? undefined} data-locked-value={value?.locked_value ?? undefined} data-config-allowed={isClosed ? allowed.join(",") : undefined} data-config-validation={error ? "codex-policy" : undefined}>
                <label htmlFor={id}>{entry.label} <span className="pw-muted">({entry.key})</span></label>
                {isClosed ? (
                  <select
                    id={id}
                    aria-label={`${entry.label} value`}
                    value={displayValue}
                    disabled={readOnly || locked || busy !== null}
                    aria-invalid={error ? true : undefined}
                    aria-describedby={`${id}-note${error ? ` ${id}-error` : ""}`}
                    onChange={(event) => onDraft(entry.key, event.target.value)}
                  >
                    {options.map((option) => (
                      <option key={option} value={option}>{option === "" ? "Not set" : option}</option>
                    ))}
                  </select>
                ) : (
                  <input
                    id={id}
                    aria-label={`${entry.label} value`}
                    value={inputValue}
                    spellCheck={false}
                    disabled={readOnly || locked || busy !== null}
                    placeholder={value?.orbyn_default ?? "Not set in profile"}
                    aria-describedby={`${id}-note`}
                    onChange={(event) => onDraft(entry.key, event.target.value)}
                  />
                )}
                <small id={`${id}-note`} className="pw-muted">
                  {readOnly
                    ? lockedKey ? `Locked by ${lockedKey.lockedBy} · ${lockedKey.reason}` : locked && value?.locked_by ? `Locked by ${value.locked_by}` : "Managed key is non-editable in this view"
                    : locked
                      ? lockedKey ? `Locked by ${lockedKey.lockedBy} · ${lockedKey.reason}` : `Locked by ${value?.locked_by ?? "the service"}; it cannot be edited here.`
                      : isClosed
                        ? `Allowed values: ${allowed.join(", ")}. Choose Not set to remove the key.`
                        : `Effective now: ${value?.effective ?? "provider default"}. Empty removes the key from the profile.`}
                </small>
                {error ? <p id={`${id}-error`} className="pw-error" role="alert" data-config-validation="codex-policy">{error}</p> : null}
              </div>
            );
          })}
        </div>
      </div>
      {!readOnly ? (
        <div className="pw-controls">
          <NativeButton size="sm" variant="primary" data-config-preview busy={busy === "preview"} disabled={busy !== null || noPending || invalid || mcpBlocked === true} onClick={onPreview}>Preview changes</NativeButton>
          <NativeButton size="sm" data-config-reset disabled={busy !== null || !view.generation || resetBlockedReason !== null} aria-describedby={resetBlockedReason ? "pw-config-reset-reason" : undefined} onClick={onReset}>Reset to Orbyn defaults</NativeButton>
        </div>
      ) : null}
      {!readOnly && resetBlockedReason ? (
        <p id="pw-config-reset-reason" className="pw-muted" data-config-reset-blocked>{resetBlockedReason}</p>
      ) : null}
      {readOnly ? (
        <p className="pw-muted" role="status" data-ownership-readonly-note>
          Every managed key is non-editable. Preview and Reset are unavailable; nothing is written in this view.
        </p>
      ) : invalid ? (
        <p className="pw-muted" role="alert" data-config-validation="codex-policy">Fix the highlighted value{Object.keys(errors).length === 1 ? "" : "s"} before previewing. Nothing is written.</p>
      ) : mcpBlocked ? (
        <p className="pw-muted" role="alert" data-mcp-validation="true">Fix the highlighted MCP server value before previewing. Nothing is written.</p>
      ) : pendingCount > 0 || mcpPending > 0 ? (
        <p className="pw-muted" role="status">{pendingCount > 0 ? `${pendingCount} managed key${pendingCount === 1 ? "" : "s"} changed in the draft` : ""}{pendingCount > 0 && mcpPending > 0 ? " and " : ""}{mcpPending > 0 ? `${mcpPending} MCP server change${mcpPending === 1 ? "" : "s"} staged` : ""}; nothing is written until the preview is applied.</p>
      ) : !resetBlockedReason && own.lockedKeys.length > 0 ? (
        <p className="pw-muted">Locked keys are never written; preview and reset cannot bypass a lock. Only editable keys are written.</p>
      ) : null}
    </>
  );
}
