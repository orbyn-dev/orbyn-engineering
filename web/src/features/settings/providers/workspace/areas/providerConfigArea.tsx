/** Settings → Providers → Config ownership (frames provider-config, provider-config-conflict): read effective config, preview, write, reset and show a real 409 conflict from the W10 config endpoints. */
import { useEffect, useState } from "react";
import type { EngineStatus } from "../../../../../api/types";
import type { ConfigChange } from "../../../../../generated/ConfigChange";
import type { ConfigEdit } from "../../../../../generated/ConfigEdit";
import type { ProviderConfigApplyResult } from "../../../../../generated/ProviderConfigApplyResult";
import type { ProviderConfigPreview } from "../../../../../generated/ProviderConfigPreview";
import type { ProviderConfigView } from "../../../../../generated/ProviderConfigView";
import { useAsync, toFailure } from "../../../../../lib/useAsync";
import { ConfirmDialog } from "../../../../../ui/Dialog";
import { NativeButton } from "../../../../../ui/native";
import { ApiFailure, api } from "../../../api";
import { Callout, Facts, SummaryStrip, TonePill } from "../providerReadinessUi";
import { familyOf, shortenHome } from "../providerWorkspaceData";
import { useDraftValue } from "../state/providerDrafts";
import type { MatrixEntry } from "../providerWorkspaceData";
import { ComparePanels, ConfigRulesCallouts, SOURCE_LABEL, changeText, editsFor, initialFor, sourceSummary, type ConfigConflict, type ConfigNotice } from "./providerConfigParts";
import {
  PreviousVersionBox, RestoreConfirmDialog, priorVersionFact, restoreFact, useConfigRestore,
} from "./providerConfigRestore";

export interface ConfigAreaProps {
  engine: EngineStatus;
  engines: readonly EngineStatus[];
  matrix: MatrixEntry | null;
  onOpenStates(): void;
  onOpenShared(): void;
}

const ANTIGRAVITY_CONFIG: ProviderConfigView = {
  engine: "antigravity",
  supported: false,
  exists: true,
  managed_keys: [],
  values: [],
  preserved_fields: 0,
  unsupported: {
    reason: "Antigravity keeps its own configuration and sign-in settings in Antigravity. Orbyn does not edit an Antigravity profile; its setup stays with the provider.",
    reopen_native: true,
    reopen_hint: "Antigravity's own settings or configuration",
  },
  applies: "restart",
};

export function ConfigArea({ engine, engines, onOpenStates, onOpenShared }: ConfigAreaProps) {
  const family = familyOf(engine);
  // Antigravity's `/config` path is its own setup route (auth method, project, location); profile ownership is not served there.
  const isAntigravity = family === "antigravity";
  const connections = engines.filter((entry) => entry.instance_of === family);
  const targets = [{ id: engine.id, label: engine.name }, ...connections.map((entry) => ({ id: entry.id, label: entry.name }))];
  // The unsent Config draft (edit mode, values, preview and its edits) is kept per engine and target, so a readiness
  // Recheck/Recheck all, model refresh, window refocus or tab/page switch never discards it. Saving, resetting, discarding
  // or switching ownership to Orbyn clears it through the same setters. Conflict, notice and prior generation are
  // transient server-derived outcomes and stay local to this mount, so a later revisit never shows a stale result.
  const [storedTarget, setTarget] = useDraftValue<string>(`config-target:${engine.id}`, engine.id);
  const target = targets.some((entry) => entry.id === storedTarget) ? storedTarget : engine.id;
  useEffect(() => { if (storedTarget !== target) setTarget(target); }, [storedTarget, target, setTarget]);
  const config = useAsync<ProviderConfigView>(`provider-config:${target}`, (signal) => api.providerConfig(target, signal), { enabled: !isAntigravity, fresh: true });
  const view = isAntigravity ? ANTIGRAVITY_CONFIG : config.data;
  const slot = `config:${engine.id}:${target}`;
  const [ownership, setOwnership] = useDraftValue<"orbyn" | "edit">(`${slot}:ownership`, "orbyn");
  const [drafts, setDrafts] = useDraftValue<Record<string, string>>(`${slot}:drafts`, {});
  const [preview, setPreview] = useDraftValue<ProviderConfigPreview | null>(`${slot}:preview`, null);
  const [conflict, setConflict] = useState<ConfigConflict | null>(null);
  const [notice, setConfigNotice] = useState<ConfigNotice | null>(null);
  const [edits, setEdits] = useDraftValue<ConfigEdit[] | null>(`${slot}:edits`, null);
  const [busy, setBusy] = useState<"preview" | "apply" | "reset" | "keep" | "restore" | null>(null);
  const [confirmReset, setConfirmReset] = useState(false);

  useEffect(() => {
    setConfirmReset(false);
    setConflict(null);
    setConfigNotice(null);
  }, [target]);

  const supported = view?.supported === true;
  const editing = supported && ownership === "edit";
  const pendingEdits = view ? editsFor(view, drafts) : [];
  const pendingCount = pendingEdits.length;
  const fileLabel = view?.path ? shortenHome(view.path) : view?.format ?? "profile";

  const clearPreview = () => { setPreview(null); setEdits(null); setConflict(null); };
  const clearDrafts = () => { setDrafts({}); clearPreview(); };

  const describeFailure = (failure: unknown): ApiFailure => (failure instanceof ApiFailure ? failure : toFailure(failure));

  const enterConflict = async (failure: ApiFailure, pending: ConfigEdit[], reset: boolean) => {
    const detail = failure.detail as { current_generation?: string; expected_generation?: string } | null | undefined;
    setPreview(null);
    setConflict({
      message: failure.message,
      ...(detail?.current_generation === undefined ? {} : { current: detail.current_generation }),
      ...(detail?.expected_generation === undefined ? {} : { expected: detail.expected_generation }),
      disk: null,
      pending,
      reset,
    });
    try {
      const fresh = await api.providerConfig(target);
      config.setData(fresh);
      setConflict((current) => (current ? { ...current, disk: fresh } : current));
    } catch {
      // The conflict state still shows the preview and the generations the service named.
    }
  };

  const reportFailure = (failure: unknown, fallbackTitle: string) => {
    const apiFailure = describeFailure(failure);
    if (apiFailure.code === "config_conflict") return null;
    setConfigNotice({ tone: "alert", title: fallbackTitle, text: apiFailure.message });
    return apiFailure;
  };

  const applyPreview = async (edits: ConfigEdit[], previewed: ProviderConfigPreview) => {
    setBusy("apply");
    try {
      const result: ProviderConfigApplyResult = await api.writeProviderConfig(target, {
        edits,
        expected_generation: previewed.config.generation ?? "",
      });
      config.setData(result.config);
      setDrafts({});
      setPreview(null);
      setEdits(null);
      setConflict(null);
      setConfigNotice({
        tone: "ok",
        title: result.unchanged ? "Nothing changed" : `Written · ${result.changes.length} change${result.changes.length === 1 ? "" : "s"}`,
        text: result.prior_generation
          ? `The profile was updated atomically. Prior generation: ${result.prior_generation}. Restoring a prior version isn't available from this service yet.`
          : "The profile was updated atomically. Comments and unknown fields were preserved.",
      });
    } catch (failure) {
      const apiFailure = describeFailure(failure);
      if (apiFailure.code === "config_conflict") await enterConflict(apiFailure, edits, false);
      else {
        reportFailure(apiFailure, "Couldn't write the profile");
        void config.reload();
      }
    } finally {
      setBusy(null);
    }
  };

  const runPreview = async () => {
    if (!view || pendingCount === 0) {
      setConfigNotice({ tone: "warn", title: "Nothing to preview", text: "Change at least one managed value (or clear one to remove it from the profile)." });
      return;
    }
    setBusy("preview");
    setConfigNotice(null);
    try {
      const result = await api.previewProviderConfig(target, { edits: pendingEdits, reset: false });
      setPreview(result);
      setEdits(pendingEdits);
      setConflict(null);
    } catch (failure) {
      reportFailure(failure, "Couldn't preview the change");
    } finally {
      setBusy(null);
    }
  };

  const runReset = async (expected: string): Promise<void> => {
    setBusy("reset");
    try {
      const result = await api.resetProviderConfig(target, { expected_generation: expected });
      config.setData(result.config);
      setDrafts({});
      setPreview(null);
      setEdits(null);
      setConflict(null);
      setConfigNotice({
        tone: "ok",
        title: result.unchanged ? "Nothing to reset" : "Managed keys reset to Orbyn defaults",
        text: "Managed keys were removed from the profile; comments and unknown fields were preserved.",
      });
    } catch (failure) {
      const apiFailure = describeFailure(failure);
      if (apiFailure.code === "config_conflict") await enterConflict(apiFailure, [], true);
      else reportFailure(apiFailure, "Couldn't reset the profile");
    } finally {
      setBusy(null);
    }
  };

  const reReadAndCompare = async () => {
    if (!conflict) return;
    setBusy("keep");
    try {
      const fresh = await api.providerConfig(target);
      config.setData(fresh);
      if (conflict.reset) {
        setConflict(null);
        setPreview(null);
        setConfigNotice({ tone: "warn", title: "Re-read the profile", text: "Nothing was written. Review the current values and reset again." });
        return;
      }
      const nextPreview = await api.previewProviderConfig(target, { edits: conflict.pending, reset: false });
      setPreview(nextPreview);
      setEdits(conflict.pending);
      setDrafts(Object.fromEntries(conflict.pending.map((edit) => [edit.key, edit.value ?? ""])));
      setConflict(null);
    } catch (failure) {
      reportFailure(failure, "Couldn't re-read the profile");
    } finally {
      setBusy(null);
    }
  };

  const keepMyVersion = async () => {
    if (!conflict) return;
    setBusy("keep");
    try {
      const fresh = await api.providerConfig(target);
      config.setData(fresh);
      if (conflict.reset) {
        await runReset(fresh.generation ?? "");
        return;
      }
      const nextPreview = await api.previewProviderConfig(target, { edits: conflict.pending, reset: false });
      setPreview(nextPreview);
      setEdits(conflict.pending);
      setConflict(null);
      setBusy("apply");
      try {
        const result = await api.writeProviderConfig(target, { edits: conflict.pending, expected_generation: nextPreview.config.generation ?? "" });
        config.setData(result.config);
        setDrafts({});
        setPreview(null);
        setEdits(null);
        setConfigNotice({
          tone: "ok",
          title: `Your version was written · ${result.changes.length} change${result.changes.length === 1 ? "" : "s"}`,
          text: "The file was re-read before writing; comments and unknown fields were preserved.",
        });
      } catch (failure) {
        const apiFailure = describeFailure(failure);
        if (apiFailure.code === "config_conflict") await enterConflict(apiFailure, conflict.pending, false);
        else reportFailure(apiFailure, "Couldn't write the profile");
      }
    } catch (failure) {
      reportFailure(failure, "Couldn't re-read the profile");
    } finally {
      setBusy(null);
    }
  };

  const { confirmRestore, setConfirmRestore, runRestore } = useConfigRestore({
    target,
    view,
    config,
    clearCommitted: () => { setDrafts({}); setPreview(null); setEdits(null); setConflict(null); },
    setNotice: setConfigNotice,
    setBusy: (next) => setBusy(next),
  });

  const discardPreview = () => {
    clearDrafts();
    setConfigNotice(null);
  };

  const changeOwnership = (next: "orbyn" | "edit") => {
    setOwnership(next);
    if (next === "orbyn") clearDrafts();
    setConfigNotice(null);
    setConflict(null);
  };

  if (config.status === "loading" && !view) {
    return (
      <div className="pw-config">
        <p className="pw-muted" role="status">Reading configuration…</p>
      </div>
    );
  }
  if (!view) {
    return (
      <div className="pw-config">
        <Callout title="Couldn't read the configuration" tone="alert" actions={<NativeButton size="sm" onClick={() => config.reload()}>Retry</NativeButton>}>
          <p>{config.error?.message ?? "The service did not answer."}</p>
        </Callout>
      </div>
    );
  }

  const openNote = "Opening a file in an editor isn't available from this service yet; the profile path is shown above.";
  const unsupported = view.unsupported;
  const changedKeys = conflict ? (conflict.reset ? view.managed_keys.map((entry) => entry.key) : conflict.pending.map((edit) => edit.key)) : [];

  return (
    <div className="pw-config">
      {targets.length > 1 ? (
        <div className="pw-inline-form">
          <label className="pw-field" htmlFor="pw-config-target">
            Configuration for
            <select id="pw-config-target" value={target} onChange={(event) => setTarget(event.target.value)}>
              {targets.map((entry) => <option key={entry.id} value={entry.id}>{entry.label}</option>)}
            </select>
          </label>
        </div>
      ) : null}
      <SummaryStrip>
        <span>Effective source <b>{sourceSummary(view)}</b></span>
        <span>Profile path <b>{view.path ? shortenHome(view.path) : unsupported?.reopen_hint ?? "Not reported by the service"}</b></span>
        <span>Config editing <b>{view.supported ? "Supported profile · preview and validate available" : "Unsupported · provider's own configuration"}</b></span>
      </SummaryStrip>
      {config.error ? <p className="pw-error" role="alert">{config.error.message}</p> : null}
      {notice ? (
        <Callout title={notice.title} tone={notice.tone}>
          <p>{notice.text}</p>
        </Callout>
      ) : null}
      {!supported ? (
        <>
          <Callout title="Orbyn-only defaults are in effect; this provider's profile is not edited" tone="warn">
            <p>{unsupported?.reason ?? "This provider keeps its own configuration."}</p>
            {unsupported?.reopen_native ? (
              <p>
                <b>Open native configuration:</b> {unsupported.reopen_hint ?? "Use the provider's own settings or configuration file."} Orbyn
                leaves the file to the provider and writes nothing here.
              </p>
            ) : (
              <p>There is no separate native configuration file to open for this provider.</p>
            )}
          </Callout>
          <div className="pw-controls">
            <NativeButton size="sm" variant="primary" disabled aria-describedby="pw-config-open-note">Open profile file</NativeButton>
            <NativeButton size="sm" disabled>Preview changes</NativeButton>
            <NativeButton size="sm" disabled>Reset to Orbyn defaults</NativeButton>
            <span className="pw-muted" id="pw-config-open-note">{openNote}</span>
          </div>
        </>
      ) : (
        <>
          <Callout title="Ownership is an explicit choice">
            <p>
              Orbyn-only defaults is the safe default: Orbyn applies model, effort and variant in its own session and never edits provider
              files. Editing a supported profile is deliberate and always previewed before writing.
            </p>
          </Callout>
          <fieldset className="pw-radio-group" aria-describedby="pw-config-ownership-note">
            <legend className="pw-sr-only">Config ownership</legend>
            <label className={ownership === "orbyn" ? "pw-radio is-selected" : "pw-radio"}>
              <input type="radio" name="pw-config-ownership" value="orbyn" aria-label="Orbyn-only defaults" checked={ownership === "orbyn"} onChange={() => changeOwnership("orbyn")} />
              <span>
                <b>Orbyn-only defaults</b>
                <small>Provider files stay untouched; Orbyn applies the saved values itself.</small>
              </span>
            </label>
            <label className={ownership === "edit" ? "pw-radio is-selected" : "pw-radio"}>
              <input type="radio" name="pw-config-ownership" value="edit" aria-label="Edit supported profile" checked={ownership === "edit"} onChange={() => changeOwnership("edit")} />
              <span>
                <b>Edit supported profile</b>
                <small>{view.exists ? `${fileLabel} · supported · preview, validate, write atomically.` : `${fileLabel} · does not exist yet; a write creates it.`}</small>
              </span>
            </label>
          </fieldset>
          <p className="pw-muted" id="pw-config-ownership-note">
            {editing ? "Edit a managed key below, then preview before writing. Nothing is written until you apply the preview." : "Nothing is written in this view. Choose Edit supported profile to prepare a change."}
          </p>
        </>
      )}

      <h3 className="pw-h">Effective configuration</h3>
      <Facts items={[
        ["Effective source", sourceSummary(view)],
        ["Profile path", view.path ? shortenHome(view.path) : unsupported?.reopen_hint ?? "Not reported by the service"],
        ["Locks", view.locks_unknown ? "Managed policy settings exist but could not be read; edits are refused" : view.values.some((value) => value.locked_value !== undefined) ? view.values.filter((value) => value.locked_value !== undefined).map((value) => value.key).join(", ") + " · managed policy" : "None reported"],
        ["Overrides", view.active_profile ? `Active profile ${view.active_profile} overrides base values` : "None reported"],
        ["Compatibility", view.supported ? `Supported ${view.format?.toUpperCase() ?? "profile"} · preview and validate available` : "Unsupported profile · provider's own configuration"],
        ["Prior version", priorVersionFact(view.previous, { supported: view.supported })],
        ["Restore", restoreFact(view.previous, view.supported, editing)],
      ]} />
      {view.values.length > 0 ? (
        <div className="pw-table-wrap">
          <table className="pw-table" aria-label="Effective configuration">
            <thead>
              <tr><th scope="col">Key</th><th scope="col">Effective</th><th scope="col">Source</th><th scope="col">Orbyn default</th><th scope="col">Profile value</th><th scope="col">Overridden or locked</th></tr>
            </thead>
            <tbody>
              {view.values.map((value) => {
                const managed = view.managed_keys.find((entry) => entry.key === value.key);
                return (
                  <tr key={value.key}>
                    <th scope="row"><b>{managed?.label ?? value.key}</b><small>{value.key}</small></th>
                    <td><b>{value.effective ?? "Provider default"}</b></td>
                    <td>{SOURCE_LABEL[value.effective_source] ?? value.effective_source}</td>
                    <td>{value.orbyn_default ?? "—"}</td>
                    <td>{value.profile ?? value.profile_base ?? "Not set"}</td>
                    <td>
                      {value.locked_value !== undefined ? <span><b>{value.locked_value}</b><small>{value.locked_by ?? "Locked"}</small></span> : value.overridden && value.overridden.length > 0 ? <span>{value.overridden.map((entry) => `${entry.value} (${SOURCE_LABEL[entry.source] ?? entry.source})`).join(", ")}</span> : "—"}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      ) : null}
      {view.notes && view.notes.length > 0 ? <ul className="pw-key-list">{view.notes.map((note) => <li key={note}>{note}</li>)}</ul> : null}

      {editing ? (
        <>
          <h3 className="pw-h">Edit managed keys</h3>
          <div className="pw-box">
            <b>{fileLabel}</b>
            <p>Only Orbyn-managed keys are shown; every other key, table and comment stays untouched and is never echoed here. Clear a value to remove that key from the profile.</p>
            <div className="pw-config-fields">
              {view.managed_keys.map((entry) => {
                const value = view.values.find((candidate) => candidate.key === entry.key);
                const locked = !entry.editable || value?.locked_value !== undefined;
                const id = `pw-config-${entry.key.replace(/[^a-z0-9]/gi, "-")}`;
                const current = value ? initialFor(value) : "";
                const inputValue = drafts[entry.key] ?? current;
                return (
                  <div className="pw-field" key={entry.key}>
                    <label htmlFor={id}>{entry.label} <span className="pw-muted">({entry.key})</span></label>
                    <input
                      id={id}
                      aria-label={`${entry.label} value`}
                      value={inputValue}
                      spellCheck={false}
                      disabled={locked || busy !== null}
                      placeholder={value?.orbyn_default ?? "Not set in profile"}
                      aria-describedby={`${id}-note`}
                      onChange={(event) => {
                        setDrafts({ ...drafts, [entry.key]: event.target.value });
                        if (preview) clearPreview();
                      }}
                    />
                    <small id={`${id}-note`} className="pw-muted">
                      {locked
                        ? `Locked by ${value?.locked_by ?? "the service"}; it cannot be edited here.`
                        : entry.allowed && entry.allowed.length > 0
                          ? `Allowed values: ${entry.allowed.join(", ")}. Empty removes the key.`
                          : `Effective now: ${value?.effective ?? "provider default"}. Empty removes the key from the profile.`}
                    </small>
                  </div>
                );
              })}
            </div>
          </div>
          <div className="pw-controls">
            <NativeButton size="sm" variant="primary" busy={busy === "preview"} disabled={busy !== null || pendingCount === 0} onClick={() => void runPreview()}>Preview changes</NativeButton>
            <NativeButton size="sm" disabled={busy !== null || !view.generation} onClick={() => setConfirmReset(true)}>Reset to Orbyn defaults</NativeButton>
            <NativeButton size="sm" disabled aria-describedby="pw-config-open-note">Open profile file</NativeButton>
            <span className="pw-muted" id="pw-config-open-note">{openNote}</span>
          </div>
          {pendingCount > 0 ? <p className="pw-muted" role="status">{pendingCount} managed key{pendingCount === 1 ? "" : "s"} changed in the draft; nothing is written until the preview is applied.</p> : null}
        </>
      ) : null}

      {conflict ? (
        <>
          <Callout title={`${fileLabel} changed on disk`} tone="alert">
            <p>
              Orbyn re-read the file before saving. Your preview is kept beside the disk version so you can compare them; comments and
              unknown fields stay untouched. {conflict.message}
            </p>
          </Callout>
          <div className="pw-box">
            <b>Conflict: {changedKeys.join(", ")} differ{changedKeys.length === 1 ? "s" : ""}</b>
            <TonePill tone="wait" label="Not written" />
            <ComparePanels conflict={conflict} view={view} />
            <Facts items={[
              ["Last read", conflict.expected ? `generation ${conflict.expected}` : "Not reported"],
              ["Disk generation", conflict.current ?? "Not named by the service"],
              ["Your preview", "Kept · not written"],
              ["Comments", view.format === "toml" ? "Preserved" : "Not applicable (JSON)"],
              ["Unknown fields", "Preserved · never echoed"],
              ["Prior version", priorVersionFact(view.previous, { supported: true, conflict: true })],
              ["Restore", restoreFact(view.previous, true, true)],
              ["Writes", "None yet"],
            ]} />
          </div>
          {view.previous ? (
            <PreviousVersionBox previous={view.previous} title="Previous version · restore available after Re-read" showAction={false} busy={busy !== null} />
          ) : null}
          <div className="pw-controls">
            <NativeButton size="sm" variant="primary" busy={busy === "keep"} disabled={busy !== null} onClick={() => void reReadAndCompare()}>Re-read and compare</NativeButton>
            <NativeButton size="sm" busy={busy === "keep" || busy === "apply"} disabled={busy !== null} onClick={() => void keepMyVersion()}>Keep my version</NativeButton>
            {view.previous ? (
              <NativeButton size="sm" busy={busy === "restore"} disabled={busy !== null} onClick={() => setConfirmRestore(view.previous ?? null)}>Restore previous version</NativeButton>
            ) : null}
            <NativeButton size="sm" disabled={busy !== null} onClick={discardPreview}>Discard preview</NativeButton>
            <span className="pw-muted">
              {view.previous
                ? "Restore is Person-only and local-only; confirmation names the snapshot time; a stale generation returns 409 config_conflict and writes nothing."
                : "No snapshot matches this profile generation; a snapshot from an older generation is dropped when the file changes outside Orbyn."}
            </span>
          </div>
          <Callout title="Recover the prior version" tone="warn">
            <p>
              A refused write leaves the profile as it was. A successful write or reset captures one private snapshot of the exact replaced
              bytes for 7 days, and Restore previous version is enabled when that snapshot matches the current profile generation. Restore
              re-reads the profile first, refuses a stale generation with 409 config_conflict, validates the snapshot and writes atomically;
              it is Person-only and local-only, asks for confirmation naming the snapshot time, and never runs automatically. A snapshot for an
              older generation is dropped when the file changes outside Orbyn.
            </p>
          </Callout>
        </>
      ) : preview ? (
        <>
          <h3 className="pw-h">Preview changes</h3>
          <div className="pw-box">
            <b>{fileLabel}</b>
            <p>
              {preview.unchanged
                ? "No change: the profile already has these values. Nothing would be written."
                : `${preview.changes.length} managed key${preview.changes.length === 1 ? "" : "s"} would change. Nothing is written yet.`}
            </p>
            {preview.changes.length > 0 ? (
              <div className="pw-table-wrap">
                <table className="pw-table" aria-label="Preview changes">
                  <thead>
                    <tr><th scope="col">Key</th><th scope="col">Profile before</th><th scope="col">Profile after</th><th scope="col">Effective before</th><th scope="col">Effective after</th></tr>
                  </thead>
                  <tbody>
                    {preview.changes.map((change: ConfigChange) => (
                      <tr key={change.key}>
                        <th scope="row"><b>{view.managed_keys.find((entry) => entry.key === change.key)?.label ?? change.key}</b><small>{change.key}</small></th>
                        <td>{changeText(change.before)}</td>
                        <td><b>{changeText(change.after)}</b></td>
                        <td>{changeText(change.effective_before)}</td>
                        <td>{changeText(change.effective_after)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : null}
            <div className="pw-tags">
              <TonePill tone={preview.preserves_comments ? "good" : "muted"} label={preview.preserves_comments ? "Comments preserved" : "Comments not applicable (JSON)"} />
              <TonePill tone="good" label="Unknown fields preserved" />
            </div>
            {preview.config.generation !== view.generation ? (
              <p className="pw-muted">This preview was prepared against an older generation; apply will ask the service to re-check it.</p>
            ) : null}
          </div>
          <div className="pw-controls">
            <NativeButton size="sm" variant="primary" busy={busy === "apply"} disabled={busy !== null || preview.unchanged || !preview.config.generation} onClick={() => void applyPreview(edits ?? pendingEdits, preview)}>Apply changes</NativeButton>
            <NativeButton size="sm" disabled={busy !== null} onClick={discardPreview}>Discard preview</NativeButton>
          </div>
        </>
      ) : null}

      {!editing && supported ? (
        <div className="pw-controls">
          <NativeButton size="sm" variant="primary" onClick={() => changeOwnership("edit")}>Edit supported profile</NativeButton>
          <NativeButton size="sm" disabled={!view.generation || busy !== null} onClick={() => setConfirmReset(true)}>Reset to Orbyn defaults</NativeButton>
        </div>
      ) : null}

      {supported && editing && !conflict && view.previous ? (
        <>
          <h3 className="pw-h">Previous version</h3>
          <PreviousVersionBox previous={view.previous} busy={busy !== null} onRestore={() => setConfirmRestore(view.previous ?? null)} />
        </>
      ) : null}

      <ConfigRulesCallouts onOpenStates={onOpenStates} onOpenShared={onOpenShared} />

      {confirmRestore ? (
        <RestoreConfirmDialog
          previous={confirmRestore}
          fileLabel={fileLabel}
          expectedGeneration={view.generation ?? confirmRestore.generation}
          onConfirm={async () => { await runRestore(confirmRestore); }}
          onClose={() => setConfirmRestore(null)}
        />
      ) : null}

      {confirmReset ? (
        <ConfirmDialog
          title="Reset managed keys to Orbyn defaults?"
          confirmLabel="Reset managed keys"
          tone="danger"
          onClose={() => setConfirmReset(false)}
          onConfirm={async () => {
            setConfirmReset(false);
            await runReset(view.generation ?? "");
          }}
        >
          <p>
            Every Orbyn-managed key is removed from {fileLabel}; other keys, tables and comments stay untouched. Writes happen only if
            the file still matches generation {view.generation ?? "read"}.
          </p>
        </ConfirmDialog>
      ) : null}
    </div>
  );
}