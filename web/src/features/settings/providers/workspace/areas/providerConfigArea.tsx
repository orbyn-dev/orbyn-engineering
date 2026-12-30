/** Settings → Providers → Config ownership (frames provider-config, provider-config-conflict): read effective config, preview, write, reset and show a real 409 conflict from the W10 config endpoints. */
import { useEffect, useRef, useState } from "react";
import type { EngineStatus } from "../../../../../api/types";
import type { ConfigChange } from "../../../../../generated/ConfigChange";
import type { ConfigEdit } from "../../../../../generated/ConfigEdit";
import type { ProviderConfigPreview } from "../../../../../generated/ProviderConfigPreview";
import type { ProviderConfigView } from "../../../../../generated/ProviderConfigView";
import { useAsync, toFailure } from "../../../../../lib/useAsync";
import { ConfirmDialog } from "../../../../../ui/Dialog";
import { NativeButton } from "../../../../../ui/native";
import { ApiFailure, api } from "../../../api";
import { Callout, Facts, SummaryStrip, TonePill } from "../providerReadinessUi";
import { familyOf, shortenHome } from "../providerWorkspaceData";
import { useConfigPreview, withoutAcknowledgedDrafts, withoutAcknowledgedMcpEdits } from "./mcp/useConfigPreview";
import { useDraftValue } from "../state/providerDrafts";
import { ANTIGRAVITY_CONFIG, ComparePanels, ConfigRulesCallouts, SOURCE_LABEL, changeText, closedKeyErrors, configOwnershipOf, editsFor, resetBlockedReasonOf, sourceSummary, type ConfigConflict, type ConfigNotice } from "./providerConfigParts";
import { ConfigMcpSection, McpPreviewTable, configMcpOf, type ConfigMcpEdit } from "./mcp/providerConfigMcpUi";
import { ConfigOwnershipCallouts, ConfigOwnershipEditBox, ConfigOwnershipNotes, configEditingSummary, ownershipFacts } from "./providerConfigOwnershipUi";
import {
  PreviousVersionBox, RestoreConfirmDialog, priorVersionFact, restoreFact, useConfigRestore, writeSuccessText,
} from "./providerConfigRestore";

export interface ConfigAreaProps {
  engine: EngineStatus;
  engines: readonly EngineStatus[];
}


export function ConfigArea({ engine, engines }: ConfigAreaProps) {
  const family = familyOf(engine);
  const isCodex = family === "codex";
  // Antigravity's `/config` path is its own setup route (auth method, project, location); profile ownership is not served there.
  const isAntigravity = family === "antigravity";
  const connections = engines.filter((entry) => entry.instance_of === family);
  const targets = [{ id: engine.id, label: engine.name }, ...connections.map((entry) => ({ id: entry.id, label: entry.name }))];
  // Ordinary drafts survive target switches. Write-only inputs and their previews stay local.
  const [storedTarget, setTarget] = useDraftValue<string>(`config-target:${engine.id}`, engine.id);
  const target = targets.some((entry) => entry.id === storedTarget) ? storedTarget : engine.id;
  useEffect(() => { if (storedTarget !== target) setTarget(target); }, [storedTarget, target, setTarget]);
  const config = useAsync<ProviderConfigView>(`provider-config:${target}`, (signal) => api.providerConfig(target, signal), { enabled: !isAntigravity, fresh: true });
  const view = isAntigravity ? ANTIGRAVITY_CONFIG : config.data;
  const slot = `config:${engine.id}:${target}`;
  const [ownership, setOwnership] = useDraftValue<"orbyn" | "edit">(`${slot}:ownership`, "orbyn");
  const [drafts, setDrafts] = useDraftValue<Record<string, string>>(`${slot}:drafts`, {});
  const [mcpEdits, setMcpEdits] = useState<ConfigMcpEdit[]>([]);
  const { preview, setPreview, clearAcknowledgedPreview } = useConfigPreview(slot, mcpEdits);
  const [mcpError, setMcpError] = useState<string | null>(null);
  const [conflict, setConflict] = useState<ConfigConflict | null>(null);
  const [notice, setConfigNotice] = useState<ConfigNotice | null>(null);
  const [edits, setEdits] = useDraftValue<ConfigEdit[] | null>(`${slot}:edits`, null);
  const [busy, setBusyState] = useState<"preview" | "apply" | "reset" | "keep" | "restore" | null>(null);
  const busyRef = useRef(busy);
  const setBusy = (next: "preview" | "apply" | "reset" | "keep" | "restore" | null) => { busyRef.current = next; setBusyState(next); };
  const [confirmReset, setConfirmReset] = useState(false);
  const conflictRecoveryRef = useRef<HTMLButtonElement | null>(null);
  const focusConflictRef = useRef(false);
  const conflictTriggerRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    setConfirmReset(false);
    setConflict(null);
    setConfigNotice(null);
    setMcpEdits([]);
    setMcpError(null);
  }, [target]);

  const configOwnership = view ? configOwnershipOf(view, isCodex) : null;
  const readOnlyConfig = configOwnership?.readOnly === true;
  useEffect(() => {
    if (!conflict) { if (busy === null) { focusConflictRef.current = false; conflictTriggerRef.current = null; } return; }
    if (!focusConflictRef.current || readOnlyConfig || busy !== null) return;
    focusConflictRef.current = false;
    const trigger = conflictTriggerRef.current;
    conflictTriggerRef.current = null;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && active !== trigger) return;
    conflictRecoveryRef.current?.focus();
  }, [conflict, busy, readOnlyConfig]);
  const supported = view?.supported === true;
  const editing = supported && ownership === "edit" && !readOnlyConfig;
  const pendingEdits = view ? editsFor(view, drafts) : [];
  const pendingCount = pendingEdits.length;
  const validation = view ? closedKeyErrors(view, drafts, isCodex) : {};
  const invalid = Object.keys(validation).length > 0;
  const totalPending = pendingCount + mcpEdits.length;
  const blocked = invalid || mcpError !== null;
  const fileLabel = view?.path ? shortenHome(view.path) : view?.format ?? "profile";

  const clearPreview = () => { setPreview(null); setEdits(null); setConflict(null); };
  const clearMcp = () => { setMcpEdits([]); setMcpError(null); };
  const clearDrafts = () => { setDrafts({}); clearMcp(); clearPreview(); };
  const configMcp = (extra: ConfigMcpEdit[]) => (extra.length > 0 ? { mcp_edits: extra } : {});

  const describeFailure = (failure: unknown): ApiFailure => (failure instanceof ApiFailure ? failure : toFailure(failure));

  const enterConflict = async (failure: ApiFailure, pending: ConfigEdit[], reset: boolean, pendingMcp: ConfigMcpEdit[] = mcpEdits) => {
    const detail = failure.detail as { current_generation?: string; expected_generation?: string } | null | undefined;
    focusConflictRef.current = true;
    setPreview(null);
    setConflict({
      message: failure.message,
      ...(detail?.current_generation === undefined ? {} : { current: detail.current_generation }),
      ...(detail?.expected_generation === undefined ? {} : { expected: detail.expected_generation }),
      disk: null,
      pending,
      reset,
      mcpEdits: pendingMcp,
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
    // Round-22 B2: a stale editable view may still reach the service; it refuses with 409 and writes nothing.
    // Surface the service's reason, re-read so the editor becomes read-only, and keep the failed action unpinned.
    if (apiFailure.code === "config_read_only" || apiFailure.code === "config_locks_unknown") {
      setConfigNotice({ tone: "alert", title: "Read-only · nothing was written", text: apiFailure.message });
      void config.reload();
      return apiFailure;
    }
    if (apiFailure.code === "config_locked") {
      setConfigNotice({ tone: "alert", title: "Locked key · nothing was written", text: apiFailure.message });
      void config.reload();
      return apiFailure;
    }
    if (apiFailure.code === "config_structured_value") {
      setConfigNotice({ tone: "alert", title: "Structured value · nothing was written", text: apiFailure.message });
      void config.reload();
      return apiFailure;
    }
    setConfigNotice({ tone: "alert", title: fallbackTitle, text: apiFailure.message });
    return apiFailure;
  };
  const applyPreview = async (edits: ConfigEdit[], previewed: ProviderConfigPreview) => {
    if (busyRef.current !== null) return;
    captureTrigger();
    setBusy("apply");
    const sentDrafts = drafts;
    const sentMcpEdits = mcpEdits;
    try {
      const result = await api.writeProviderConfig(target, { edits, expected_generation: previewed.config.generation ?? "", ...configMcp(sentMcpEdits) });
      config.setData(result.config);
      setDrafts((current) => withoutAcknowledgedDrafts(current, sentDrafts));
      setMcpEdits((current) => withoutAcknowledgedMcpEdits(current, sentMcpEdits));
      if (sentMcpEdits.length > 0) setMcpError(null);
      clearAcknowledgedPreview(previewed);
      setEdits((current) => (current === edits ? null : current));
      setConflict(null);
      const totalChanges = result.changes.length + (result.mcp_changes?.length ?? 0);
      setConfigNotice({ tone: "ok", title: result.unchanged ? "Nothing changed" : `Written · ${totalChanges} change${totalChanges === 1 ? "" : "s"}`, text: writeSuccessText(result) });
    } catch (failure) {
      const apiFailure = describeFailure(failure);
      if (apiFailure.code === "config_conflict") await enterConflict(apiFailure, edits, false, sentMcpEdits);
      else { reportFailure(apiFailure, "Couldn't write the profile"); void config.reload(); }
    } finally {
      setBusy(null);
    }
  };
  const runPreview = async () => {
    if (busyRef.current !== null) return;
    if (!view || totalPending === 0 || blocked) {
      setConfigNotice({ tone: "warn", title: invalid || mcpError ? "Fix the highlighted value" : "Nothing to preview", text: invalid || mcpError ? "Fix the highlighted value before previewing. Nothing is written." : "Change at least one managed value or stage an MCP server change first." });
      return;
    }
    setBusy("preview");
    setConfigNotice(null);
    const submittedEdits = pendingEdits;
    const submittedMcp = mcpEdits;
    try {
      const result = await api.previewProviderConfig(target, { edits: submittedEdits, reset: false, ...configMcp(submittedMcp) });
      setPreview(result, submittedMcp);
      setEdits(submittedEdits);
      setConflict(null);
    } catch (failure) {
      reportFailure(failure, "Couldn't preview the change");
    } finally {
      setBusy(null);
    }
  };
  const captureTrigger = () => { conflictTriggerRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null; };
  const openResetConfirm = () => { if (busyRef.current !== null) return; captureTrigger(); setConfirmReset(true); };
  const runReset = async (expected: string): Promise<void> => {
    setBusy("reset");
    try {
      const result = await api.resetProviderConfig(target, { expected_generation: expected });
      config.setData(result.config);
      setDrafts({});
      clearMcp();
      setPreview(null);
      setEdits(null);
      setConflict(null);
      setConfigNotice({
        tone: "ok",
        title: result.unchanged ? "Nothing to reset" : "Managed keys reset to Orbyn defaults",
        text: configMcpOf(view) ? "Managed keys were removed from the profile; MCP servers, comments and unknown fields were preserved." : "Managed keys were removed from the profile; comments and unknown fields were preserved.",
      });
    } catch (failure) {
      const apiFailure = describeFailure(failure);
      if (apiFailure.code === "config_conflict") await enterConflict(apiFailure, [], true, []);
      else reportFailure(apiFailure, "Couldn't reset the profile");
    } finally {
      setBusy(null);
    }
  };
  const reReadAndCompare = async () => {
    if (!conflict || busyRef.current !== null) return;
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
      const nextPreview = await api.previewProviderConfig(target, { edits: conflict.pending, reset: false, ...configMcp(conflict.mcpEdits ?? []) });
      const inputs = conflict.mcpEdits ?? [];
      setPreview(nextPreview, inputs);
      setEdits(conflict.pending);
      setMcpEdits(inputs);
      setDrafts(Object.fromEntries(conflict.pending.map((edit) => [edit.key, edit.value ?? ""])));
      setConflict(null);
    } catch (failure) {
      reportFailure(failure, "Couldn't re-read the profile");
    } finally {
      setBusy(null);
    }
  };
  const keepMyVersion = async () => {
    if (!conflict || busyRef.current !== null) return;
    captureTrigger();
    setBusy("keep");
    try {
      const fresh = await api.providerConfig(target);
      config.setData(fresh);
      if (conflict.reset) {
        await runReset(fresh.generation ?? "");
        return;
      }
      const pendingMcp = conflict.mcpEdits ?? [];
      const nextPreview = await api.previewProviderConfig(target, { edits: conflict.pending, reset: false, ...configMcp(pendingMcp) });
      setPreview(nextPreview, pendingMcp);
      setEdits(conflict.pending);
      setMcpEdits(pendingMcp);
      setConflict(null);
      setBusy("apply");
      try {
        const result = await api.writeProviderConfig(target, { edits: conflict.pending, expected_generation: nextPreview.config.generation ?? "", ...configMcp(pendingMcp) });
        config.setData(result.config);
        setDrafts({});
        clearMcp();
        setPreview(null);
        setEdits(null);
        const totalChanges = result.changes.length + (result.mcp_changes?.length ?? 0);
        setConfigNotice({
          tone: "ok",
          title: `Your version was written · ${totalChanges} change${totalChanges === 1 ? "" : "s"}`,
          text: "The file was re-read before writing; comments and unknown fields were preserved.",
        });
      } catch (failure) {
        const apiFailure = describeFailure(failure);
        if (apiFailure.code === "config_conflict") await enterConflict(apiFailure, conflict.pending, false, pendingMcp);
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
    clearCommitted: () => { setDrafts({}); clearMcp(); setPreview(null); setEdits(null); setConflict(null); },
    setNotice: setConfigNotice,
    setBusy: (next) => setBusy(next),
  });

  const discardPreview = () => { if (busyRef.current !== null) return; clearDrafts(); setConfigNotice(null); };

  const changeOwnership = (next: "orbyn" | "edit") => {
    if (busyRef.current !== null) return;
    if (next === "edit" && readOnlyConfig) return;
    setOwnership(next);
    if (next === "orbyn") clearDrafts();
    setConfigNotice(null);
    setConflict(null);
  };

  if (config.status === "loading" && !view) return <div className="pw-config"><p className="pw-muted" role="status">Reading configuration…</p></div>;
  if (!view) {
    return (
      <div className="pw-config">
        <Callout title="Couldn't read the configuration" tone="alert" actions={<NativeButton size="sm" onClick={() => config.reload()}>Retry</NativeButton>}>
          <p>{config.error?.message ?? "The service did not answer."}</p>
        </Callout>
      </div>
    );
  }

  const unsupported = view.unsupported;
  const changedKeys = conflict ? (conflict.reset ? view.managed_keys.map((entry) => entry.key) : conflict.pending.map((edit) => edit.key)) : [];
  const own = configOwnership ?? configOwnershipOf(view, isCodex);
  const readOnly = own.readOnly;
  const resetBlockedReason = supported && !readOnly ? resetBlockedReasonOf(view) : null;
  const lockedList = own.lockedKeys.map((entry) => entry.key).join(", ");
  const facts = ownershipFacts(view, own, editing, lockedList, [
    ["Effective source", sourceSummary(view)],
    ["Profile path", view.path ? shortenHome(view.path) : unsupported?.reopen_hint ?? "Not reported by the service"],
  ]);
  return (
    <div className="pw-config" data-config-ownership={own.state ?? undefined}>
      {targets.length > 1 ? (
        <div className="pw-inline-form">
          <label className="pw-field" htmlFor="pw-config-target">
            Configuration for
            <select id="pw-config-target" disabled={busy !== null} value={target} onChange={(event) => setTarget(event.target.value)}>
              {targets.map((entry) => <option key={entry.id} value={entry.id}>{entry.label}</option>)}
            </select>
          </label>
        </div>
      ) : null}
      <SummaryStrip>
        <span>Effective source <b>{sourceSummary(view)}</b></span>
        <span>Profile path <b>{view.path ? shortenHome(view.path) : unsupported?.reopen_hint ?? "Not reported by the service"}</b></span>
        <span>Config editing <b>{configEditingSummary(view.supported, own)}</b></span>
      </SummaryStrip>
      {config.error ? <p className="pw-error" role="alert" data-config-error="load">{config.error.message}</p> : null}
      {notice ? (
        <div data-config-error={notice.tone} role={notice.tone === "ok" ? "status" : "alert"}>
          <Callout title={notice.title} tone={notice.tone}>
            <p>{notice.text}</p>
          </Callout>
        </div>
      ) : null}
      {own.relevant ? <ConfigOwnershipCallouts own={own} /> : null}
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
            <NativeButton size="sm" disabled>Preview changes</NativeButton>
            <NativeButton size="sm" disabled>Reset to Orbyn defaults</NativeButton>
          </div>
        </>
      ) : readOnly ? null : (
        <>
          <fieldset className="pw-radio-group" aria-describedby="pw-config-ownership-note">
            <legend className="pw-sr-only">Config ownership</legend>
            <label className={ownership === "orbyn" ? "pw-radio is-selected" : "pw-radio"}>
              <input type="radio" name="pw-config-ownership" value="orbyn" aria-label="Orbyn-only defaults" disabled={busy !== null} checked={ownership === "orbyn"} onChange={() => changeOwnership("orbyn")} />
              <span>
                <b>Orbyn-only defaults</b>
                <small>Provider files stay untouched; Orbyn applies the saved values itself.</small>
              </span>
            </label>
            <label className={ownership === "edit" ? "pw-radio is-selected" : "pw-radio"}>
              <input type="radio" name="pw-config-ownership" value="edit" aria-label="Edit supported profile" disabled={busy !== null} checked={ownership === "edit"} onChange={() => changeOwnership("edit")} />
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
      <Facts items={facts} />
      {view.values.length > 0 ? (
        <div className="pw-table-wrap">
          <table className="pw-table" aria-label="Effective configuration">
            <thead>
              <tr><th scope="col">Key</th><th scope="col">Effective</th><th scope="col">Source</th><th scope="col">Orbyn default</th><th scope="col">Profile value</th><th scope="col">Overridden or locked</th></tr>
            </thead>
            <tbody>
              {view.values.map((value) => {
                const managed = view.managed_keys.find((entry) => entry.key === value.key);
                const editable = !readOnly && managed?.editable !== false;
                return (
                  <tr key={value.key} data-config-key={value.key} data-editable={editable ? "true" : "false"} data-locked-by={value.locked_by ?? undefined} data-locked-value={value.locked_value ?? undefined}>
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
      <ConfigOwnershipNotes own={own} viewNotes={view.notes} />

      {editing || readOnly ? (
        <ConfigOwnershipEditBox
          view={view}
          own={own}
          readOnly={readOnly}
          fileLabel={fileLabel}
          drafts={drafts}
          busy={busy}
          pendingCount={pendingCount}
          mcpPendingCount={mcpEdits.length}
          mcpBlocked={mcpError !== null}
          errors={validation}
          onDraft={(key, value) => { if (busyRef.current !== null) return; setDrafts({ ...drafts, [key]: value }); if (preview) clearPreview(); }}
          onPreview={() => void runPreview()}
          onReset={openResetConfirm}
        />
      ) : null}
      {supported && configMcpOf(view) ? (
        <ConfigMcpSection
          mcp={configMcpOf(view)}
          editing={editing}
          readOnly={readOnly}
          busy={busy !== null}
          edits={mcpEdits}
          onEdits={(next) => { if (busyRef.current !== null) return; setMcpEdits(next); setMcpError(null); if (preview) clearPreview(); }}
          onError={setMcpError}
        />
      ) : null}
      {conflict && !readOnly ? (
        <>
          <Callout title={`${fileLabel} changed on disk`} tone="alert" role="alert">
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
            <NativeButton ref={conflictRecoveryRef} size="sm" variant="primary" busy={busy === "keep"} disabled={busy !== null} onClick={() => void reReadAndCompare()}>Re-read and compare</NativeButton>
            <NativeButton size="sm" busy={busy === "keep" || busy === "apply"} disabled={busy !== null} onClick={() => void keepMyVersion()}>Keep my version</NativeButton>
            {view.previous ? (
              <NativeButton size="sm" data-config-restore busy={busy === "restore"} disabled={busy !== null} onClick={() => setConfirmRestore(view.previous ?? null)}>Restore previous version</NativeButton>
            ) : null}
            <NativeButton size="sm" disabled={busy !== null} onClick={discardPreview}>Discard preview</NativeButton>
            <span className="pw-muted">
              {view.previous
                ? "Restore requires your confirmation on this device and never overwrites a file that changed since it was read."
                : "No snapshot matches this profile generation; a snapshot from an older generation is dropped when the file changes outside Orbyn."}
            </span>
          </div>
          <Callout title="Recover the prior version" tone="warn">
            <p>
              Each successful write keeps a 7-day private snapshot. Restore checks the current file first and asks to confirm; the snapshot is dropped if the file is edited outside Orbyn.
            </p>
          </Callout>
        </>
      ) : preview && !readOnly ? (
        <>
          <h3 className="pw-h">Preview changes</h3>
          <div className="pw-box">
            <b>{fileLabel}</b>
            <p>
              {preview.unchanged
                ? "No change: the profile already has these values. Nothing would be written."
                : `${[preview.changes.length > 0 ? `${preview.changes.length} managed key${preview.changes.length === 1 ? "" : "s"}` : null, (preview.mcp_changes?.length ?? 0) > 0 ? `${preview.mcp_changes?.length} MCP server change${preview.mcp_changes?.length === 1 ? "" : "s"}` : null].filter(Boolean).join(" and ")} ${preview.changes.length + (preview.mcp_changes?.length ?? 0) === 1 ? "is" : "are"} pending. Nothing is written yet.`}
            </p>
            {preview.mcp_changes && preview.mcp_changes.length > 0 ? <McpPreviewTable changes={preview.mcp_changes} /> : null}
            {preview.changes.length > 0 ? (
              <div className="pw-table-wrap">
                <table className="pw-table pw-preview-table" aria-label="Preview changes">
                  <thead>
                    <tr><th scope="col">Key</th><th scope="col">Profile before</th><th scope="col">Profile after</th><th scope="col">Effective before</th><th scope="col">Effective after</th></tr>
                  </thead>
                  <tbody>
                    {preview.changes.map((change: ConfigChange) => (
                      <tr key={change.key}>
                        <th scope="row"><b>{view.managed_keys.find((entry) => entry.key === change.key)?.label ?? change.key}</b><small>{change.key}</small></th>
                        <td data-label="Profile before">{changeText(change.before)}</td>
                        <td data-label="Profile after"><b>{changeText(change.after)}</b></td>
                        <td data-label="Effective before">{changeText(change.effective_before)}</td>
                        <td data-label="Effective after">{changeText(change.effective_after)}</td>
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
            <NativeButton size="sm" variant="primary" data-config-save busy={busy === "apply"} disabled={busy !== null || preview.unchanged || !preview.config.generation} onClick={() => void applyPreview(edits ?? pendingEdits, preview)}>Apply changes</NativeButton>
            <NativeButton size="sm" disabled={busy !== null} onClick={discardPreview}>Discard preview</NativeButton>
          </div>
        </>
      ) : null}

      {!editing && supported && !readOnly ? (
        <>
          <div className="pw-controls">
            <NativeButton size="sm" variant="primary" data-config-edit disabled={busy !== null} onClick={() => changeOwnership("edit")}>Edit supported profile</NativeButton>
            <NativeButton size="sm" data-config-reset disabled={!view.generation || busy !== null || resetBlockedReason !== null} aria-describedby={resetBlockedReason ? "pw-config-reset-reason" : undefined} onClick={openResetConfirm}>Reset to Orbyn defaults</NativeButton>
          </div>
          {resetBlockedReason ? <p id="pw-config-reset-reason" className="pw-muted" data-config-reset-blocked>{resetBlockedReason}</p> : null}
        </>
      ) : null}

      {supported && editing && !conflict && view.previous ? (
        <>
          <h3 className="pw-h">Previous version</h3>
          <PreviousVersionBox previous={view.previous} busy={busy !== null} onRestore={() => setConfirmRestore(view.previous ?? null)} />
        </>
      ) : null}

      <ConfigRulesCallouts />

      {confirmRestore ? (
        <RestoreConfirmDialog
          previous={confirmRestore}
          fileLabel={fileLabel}
          expectedGeneration={view.generation ?? confirmRestore.generation}
          onConfirm={async () => { await runRestore(confirmRestore); }}
          onClose={() => setConfirmRestore(null)}
        />
      ) : null}

      {confirmReset && !readOnly && !resetBlockedReason ? (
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
            Every Orbyn-managed key is removed from {fileLabel}; {configMcpOf(view) ? "MCP servers, " : ""}other keys, tables and comments stay untouched. Writes happen only if
            the file still matches generation {view.generation ?? "read"}.
          </p>
        </ConfirmDialog>
      ) : null}
    </div>
  );
}