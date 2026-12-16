/** Settings → Providers → Config ownership (frames provider-config, provider-config-conflict): Orbyn-only defaults are the safe default; profile editing awaits the config endpoints. */
import { useState } from "react";
import type { EngineStatus } from "../../../../../api/types";
import { NativeButton } from "../../../../../ui/native";
import { Callout, Facts, SummaryStrip } from "../providerReadinessUi";
import type { MatrixEntry } from "../providerWorkspaceData";

export interface ConfigAreaProps {
  engine: EngineStatus;
  matrix: MatrixEntry | null;
  onOpenStates(): void;
  onOpenShared(): void;
}

export function ConfigArea({ engine, onOpenStates, onOpenShared }: ConfigAreaProps) {
  const [ownership, setOwnership] = useState<"orbyn" | "edit">("orbyn");
  const editing = ownership === "edit";
  return (
    <div className="pw-config">
      <SummaryStrip>
        <span>Effective source <b>{editing ? "Not available" : "Orbyn-only defaults"}</b></span>
        <span>Profile path <b>Not reported by the service</b></span>
        <span>Config editing <b>Not available from this service yet</b></span>
      </SummaryStrip>
      <Callout title="Ownership is an explicit choice">
        <p>
          Orbyn-only defaults is the safe default: Orbyn applies model, effort and variant in its own session and never edits provider
          files. Editing a supported profile is deliberate and always previewed before writing.
        </p>
      </Callout>
      <fieldset className="pw-radio-group" aria-describedby="pw-config-unavailable">
        <legend className="pw-sr-only">Config ownership</legend>
        <label className={ownership === "orbyn" ? "pw-radio is-selected" : "pw-radio"}>
          <input type="radio" name="pw-config-ownership" value="orbyn" checked={ownership === "orbyn"} onChange={() => setOwnership("orbyn")} />
          <span>
            <b>Orbyn-only defaults</b>
            <small>Provider files stay untouched; Orbyn applies the saved values itself.</small>
          </span>
        </label>
        <label className={ownership === "edit" ? "pw-radio is-selected" : "pw-radio"}>
          <input type="radio" name="pw-config-ownership" value="edit" checked={editing} onChange={() => setOwnership("edit")} />
          <span>
            <b>Edit supported profile</b>
            <small>Unavailable until the service reads, previews and writes a supported profile. Nothing is written today.</small>
          </span>
        </label>
      </fieldset>
      <div id="pw-config-unavailable" className="pw-box" role="status">
        <b>Editing a profile is not available from this service yet</b>
        <p>
          {editing
            ? "This choice can’t be saved or previewed yet: no provider config read, preview or write endpoint exists. Provider files stay untouched and Orbyn-only defaults remain in effect."
            : "Orbyn-only defaults are in effect. No provider config file is read or written; model, effort and variant apply in Orbyn’s own sessions."}
        </p>
        <p className="pw-muted">
          Needed endpoints: read effective config and source/locks/overrides, preview a change with conflict detection, validate and
          write atomically, reset, and reopen the native configuration. Until they exist, no preview or write is offered.
        </p>
      </div>
      <h3 className="pw-h">Effective configuration</h3>
      <Facts items={[
        ["Effective source", editing ? "Not available" : "Orbyn-only defaults · session selection"],
        ["Profile path", "Not reported by the service"],
        ["Locks", "Not reported by the service"],
        ["Overrides", "Not reported by the service"],
        ["Compatibility", "Profile editing unavailable; native config stays with the provider"],
        ["Prior version", "None recorded"],
      ]} />
      <h3 className="pw-h">Preview changes</h3>
      <div className="pw-box">
        <b>Preview is unavailable</b>
        <p>
          Comments and unknown fields are preserved when a supported profile can be edited. Orbyn validates before writing; a failed
          validation or write leaves the file unchanged and keeps the prior version available. That contract needs the config
          endpoints above; this screen previews nothing and writes nothing.
        </p>
      </div>
      <div className="pw-controls">
        <NativeButton size="sm" variant="primary" disabled aria-describedby="pw-config-unavailable">Preview changes</NativeButton>
        <NativeButton size="sm" disabled aria-describedby="pw-config-unavailable">Reset to Orbyn defaults</NativeButton>
        <NativeButton size="sm" disabled aria-describedby="pw-config-unavailable">Open profile file</NativeButton>
      </div>
      <Callout
        title="Write rules for a supported profile"
        tone="warn"
        actions={<>
          <NativeButton size="sm" onClick={onOpenStates}>Readiness states</NativeButton>
          <NativeButton size="sm" onClick={onOpenShared}>Shared readiness record</NativeButton>
        </>}
      >
        <p>
          Re-read before writing. Detect conflicts and show both versions. Preserve comments and unknown fields. Validate. Write
          atomically. Recover the prior version on failure. No silent global edits. When editing is unsupported, offer Open native
          configuration instead and leave the file to the provider.
        </p>
      </Callout>
      <Callout title="If the file changes on disk">
        <p>
          A conflict state — file changed on disk, nothing written, disk version beside the preview, re-read and compare, keep one
          version, restore the prior Orbyn-written version, comments and unknown fields preserved — needs the config read and preview
          endpoints. It is not reachable yet; no conflict state is simulated here. Provider: {engine.name}.
        </p>
      </Callout>
    </div>
  );
}
