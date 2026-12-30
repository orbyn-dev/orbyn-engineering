/** Round-28: Codex MCP server editing in Config ownership. Reads/renders names and transports only; command/args/url are write-only and never prefilled or echoed. */
import { useEffect, useRef, useState } from "react";
import { Callout, TonePill } from "../../providerReadinessUi";
import type { ConfigMcpChange } from "../../../../../../generated/ConfigMcpChange";
import type { ConfigMcpEdit } from "../../../../../../generated/ConfigMcpEdit";
import type { ConfigMcpServer } from "../../../../../../generated/ConfigMcpServer";
import type { ConfigMcpTransport } from "../../../../../../generated/ConfigMcpTransport";
import type { ConfigMcpView } from "../../../../../../generated/ConfigMcpView";

export type { ConfigMcpChange, ConfigMcpEdit, ConfigMcpView };
export type McpEditTransport = "stdio" | "http";
export type ConfigMcpServerView = ConfigMcpServer;

export function configMcpOf(view: unknown): ConfigMcpView | null {
  const raw = (view as { mcp?: ConfigMcpView | null } | null | undefined)?.mcp;
  return raw && Array.isArray(raw.servers) ? raw : null;
}

export const MCP_STRUCTURED_COPY = "The Codex profile's `mcp_servers` has a shape Orbyn cannot edit. Edit MCP servers in the provider's own configuration.";
const printable = (value: string) => [...value].every((char) => { const code = char.charCodeAt(0); return code >= 32 && code !== 127; });
const nameError = () => "An MCP server name must be 1 to 120 printable characters.";
const transportError = (name: string) => `Choose a transport for MCP server \`${name}\`: stdio or http.`;
const stdioNeedsCommand = (name: string) => `The stdio MCP server \`${name}\` needs a command.`;
const commandBad = (name: string) => `The command for MCP server \`${name}\` must be 1 to 1024 printable characters.`;
const httpNeedsUrl = (name: string) => `The http MCP server \`${name}\` needs a URL.`;
const urlBad = (name: string) => `The URL for MCP server \`${name}\` must start with http:// or https:// and be at most 2048 characters.`;
const argsCount = (name: string) => `MCP server \`${name}\` can have at most 32 arguments.`;
const argLength = (name: string) => `Each argument for MCP server \`${name}\` must be at most 512 printable characters.`;
const maxServers = () => "The Codex profile can have at most 64 MCP servers.";
const alreadyExists = (name: string) => `MCP server \`${name}\` already exists.`;
const reservedRemoval = (name: string) => `MCP server \`${name}\` is reserved while its removal is pending. Apply or discard the pending removal first.`;
const reservedRename = (name: string) => `MCP server \`${name}\` is reserved while its rename is pending. Apply or discard the pending rename first.`;
const renameBad = (name: string) => `Use a 1 to 120 character printable name when renaming MCP server \`${name}\`.`;
const updateNoop = () => "An MCP server update must change the name, transport, command, arguments or URL.";
const normalizeName = (value: string) => value.trim();
const validName = (value: string) => { const text = normalizeName(value); return text.length >= 1 && text.length <= 120 && printable(text); };
const validUrl = (value: string) => { const text = value.trim(); return text.length >= 1 && text.length <= 2048 && /^https?:\/\/\S+$/.test(text) && printable(text); };

/** Effective servers after applying queued edits (names/transports only); used for count and active-target checks. */
export function effectiveMcpServers(servers: readonly ConfigMcpServerView[], edits: readonly ConfigMcpEdit[]): Map<string, ConfigMcpTransport> {
  const map = new Map<string, ConfigMcpTransport>(servers.map((server) => [normalizeName(server.name), server.transport]));
  for (const edit of edits) {
    const name = normalizeName(edit.name);
    if (edit.action === "remove") { map.delete(name); continue; }
    if (edit.action === "add") { map.set(name, edit.transport === "http" ? "http" : "stdio"); continue; }
    const before = map.get(name);
    if (before === undefined) continue;
    map.delete(name);
    map.set(normalizeName(edit.rename_to ?? name), edit.transport === "http" ? "http" : edit.transport === "stdio" ? "stdio" : before);
  }
  return map;
}

function reservedNameError(
  servers: readonly ConfigMcpServerView[],
  edits: readonly ConfigMcpEdit[],
  existing: Map<string, ConfigMcpTransport>,
  target: string,
  selfName?: string,
): string | null {
  const normalized = normalizeName(target);
  if (edits.some((item) => item.action === "remove" && normalizeName(item.name) === normalized)) {
    return reservedRemoval(normalized);
  }
  const persisted = servers.some((server) => normalizeName(server.name) === normalized);
  if (persisted && edits.some((item) => item.action === "update" && normalizeName(item.name) === normalized && item.rename_to && normalizeName(item.rename_to) !== normalized)) {
    return reservedRename(normalized);
  }
  const active = new Map(existing);
  const self = selfName === undefined ? null : normalizeName(selfName);
  if (self !== null) active.delete(self);
  if (active.has(normalized) || (persisted && normalized !== self)) {
    return alreadyExists(normalized);
  }
  return null;
}

interface McpForm { mode: "add" | "edit"; name: string; renameTo: string; transport: "" | McpEditTransport; command: string; argsText: string; url: string }

function parseArgs(text: string): string[] { return text.split(/\r?\n/).map((line) => line.trim()).filter((line) => line.length > 0); }

function validateForm(mcp: ConfigMcpView, edits: readonly ConfigMcpEdit[], form: McpForm): { edit?: ConfigMcpEdit; error?: string } {
  const isAdd = form.mode === "add";
  const name = isAdd ? normalizeName(form.name) : form.name;
  const otherEdits = isAdd ? edits : edits.filter((item) => normalizeName(item.name) !== normalizeName(name));
  const existing = effectiveMcpServers(mcp.servers, otherEdits);
  if (isAdd && !validName(form.name)) return { error: nameError() };
  if (isAdd) {
    const conflict = reservedNameError(mcp.servers, otherEdits, existing, name);
    if (conflict) return { error: conflict };
    if (existing.size >= 64) return { error: maxServers() };
  }
  const rename = normalizeName(form.renameTo);
  const renamed = !isAdd && rename !== "" && rename !== normalizeName(name);
  if (renamed) {
    if (!validName(rename)) return { error: renameBad(name) };
    const conflict = reservedNameError(mcp.servers, otherEdits, existing, rename, name);
    if (conflict) return { error: conflict };
  }
  const beforeTransport: ConfigMcpTransport = isAdd ? "unknown" : (mcp.servers.find((server) => server.name === name)?.transport ?? "unknown");
  if (beforeTransport === "unknown" && !isAdd) return { error: "This MCP server shape cannot be edited here." };
  const transport = form.transport;
  if (transport !== "stdio" && transport !== "http") return { error: transportError(name) };
  const transportChanged = isAdd || transport !== beforeTransport;
  const parsedArgs = parseArgs(form.argsText);
  const commandRaw = form.command;
  const command = commandRaw.trim();
  const url = form.url.trim();
  const commandEntered = commandRaw.trim() !== "";
  const urlEntered = url !== "";
  if (transport === "stdio") {
    if (urlEntered) return { error: `The stdio MCP server \`${name}\` cannot set a URL.` };
    if (transportChanged) {
      if (command === "") return { error: stdioNeedsCommand(name) };
    }
    if (commandEntered && !(command.length <= 1024 && printable(command))) return { error: commandBad(name) };
    if (parsedArgs.length > 32) return { error: argsCount(name) };
    if (parsedArgs.some((arg) => arg.length > 512 || !printable(arg))) return { error: argLength(name) };
    const edit: ConfigMcpEdit = { action: isAdd ? "add" : "update", name, ...(renamed ? { rename_to: rename } : {}) };
    if (transportChanged) edit.transport = "stdio";
    if (commandEntered) edit.command = command;
    if (parsedArgs.length > 0) edit.args = parsedArgs;
    if (!isAdd && !renamed && !transportChanged && !commandEntered && parsedArgs.length === 0) return { error: updateNoop() };
    return { edit };
  }
  if (commandEntered || parsedArgs.length > 0) return { error: `The http MCP server \`${name}\` cannot set a command or arguments.` };
  if (transportChanged) {
    if (url === "") return { error: httpNeedsUrl(name) };
  }
  if (urlEntered && !validUrl(url)) return { error: urlBad(name) };
  const edit: ConfigMcpEdit = { action: isAdd ? "add" : "update", name, ...(renamed ? { rename_to: rename } : {}) };
  if (transportChanged) edit.transport = "http";
  if (urlEntered) edit.url = url;
  if (!isAdd && !renamed && !transportChanged && !urlEntered) return { error: updateNoop() };
  return { edit };
}

export function McpPreviewTable({ changes }: { changes: readonly ConfigMcpChange[] }) {
  return (
    <div className="pw-table-wrap">
      <table className="pw-table pw-preview-table" aria-label="MCP server changes">
        <thead><tr><th scope="col">Server</th><th scope="col">Transport</th><th scope="col">Action</th><th scope="col">Connection</th></tr></thead>
        <tbody>
          {changes.map((change, index) => {
            const server = change.action === "update"
              ? `${change.name}${change.rename_to ? ` → ${change.rename_to}` : ""}`
              : change.name;
            const transport = change.action === "remove"
              ? (change.transport_before ?? "unknown")
              : change.action === "update"
                ? `${change.transport_before ?? "unknown"}${change.transport && change.transport !== change.transport_before ? ` → ${change.transport}` : ""}`
                : (change.transport ?? "unknown");
            const connection = change.action === "remove" ? "—" : change.connection_changed ? "Replaced (not shown)" : "Preserved";
            return (
              <tr key={`${change.action}:${change.name}:${index}`} data-mcp-change-action={change.action} data-mcp-change-name={change.name} data-mcp-connection-changed={change.connection_changed ? "true" : "false"}>
                <th scope="row"><b>{server}</b></th>
                <td data-label="Transport">{transport}</td>
                <td data-label="Action">{change.action === "add" ? "Add" : change.action === "update" ? "Update" : "Remove"}</td>
                <td data-label="Connection">{connection}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

const actionText = (edit: ConfigMcpEdit) => edit.action === "add"
  ? `Add ${edit.name} (${edit.transport})`
  : edit.action === "remove"
    ? `Remove ${edit.name}`
    : `Update ${edit.name}${edit.rename_to ? ` → ${edit.rename_to}` : ""}${edit.transport ? ` (${edit.transport})` : ""}`;

export function ConfigMcpSection({ mcp, editing, readOnly, busy = false, edits, onEdits, onError }: {
  mcp: ConfigMcpView | null;
  editing: boolean;
  readOnly: boolean;
  busy?: boolean;
  edits: readonly ConfigMcpEdit[];
  onEdits(next: ConfigMcpEdit[]): void;
  onError(message: string | null): void;
}) {
  const [form, setForm] = useState<McpForm | null>(null);
  const [formError, setFormError] = useState<string | null>(null);
  const addBtnRef = useRef<HTMLButtonElement>(null);
  const formInputRef = useRef<HTMLInputElement>(null);
  const editBtnRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const discardBtnRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const pendingFocus = useRef<{ kind: "open-form" } | { kind: "close-form"; editName?: string } | { kind: "discard"; index: number; prevCount: number } | null>(null);
  const serversKey = mcp ? mcp.servers.map((server) => `${server.name}:${server.transport}`).join("\n") : "";
  const prevServersKey = useRef(serversKey);
  useEffect(() => { onError(formError); }, [formError, onError]);
  useEffect(() => { if (edits.length === 0 && form === null) setFormError(null); }, [edits.length, form]);
  useEffect(() => {
    if (prevServersKey.current === serversKey) return;
    prevServersKey.current = serversKey;
    setFormError(null);
    setForm((current) => (current?.mode === "edit" && mcp && !mcp.servers.some((server) => normalizeName(server.name) === normalizeName(current.name)) ? null : current));
  }, [serversKey, mcp]);
  useEffect(() => {
    const req = pendingFocus.current;
    if (!req) return;
    const ready = req.kind === "open-form" ? form !== null : req.kind === "close-form" ? form === null : edits.length < req.prevCount;
    if (!ready) return;
    pendingFocus.current = null;
    const active = document.activeElement;
    if (active !== null && active !== document.body && active !== document.documentElement) return;
    const target = req.kind === "open-form" ? formInputRef.current
      : req.kind === "close-form" ? ((req.editName ? editBtnRefs.current.get(req.editName) : null) ?? addBtnRef.current)
        : (edits.length > 0 ? discardBtnRefs.current[Math.min(req.index, edits.length - 1)] : (addBtnRef.current ?? formInputRef.current));
    target?.focus({ preventScroll: true });
  }, [form, edits.length]);
  if (!mcp) return null;
  const canEdit = editing && !readOnly && mcp.editable && !mcp.structured;
  const lockedNote = mcp.locked_by ? `${mcp.locked_by} lock \`mcp_servers\`. Orbyn cannot change it here.` : null;
  const openAdd = (trigger?: HTMLButtonElement) => { if (busy) return; if (trigger?.contains(document.activeElement)) pendingFocus.current = { kind: "open-form" }; setForm({ mode: "add", name: "", renameTo: "", transport: "stdio", command: "", argsText: "", url: "" }); setFormError(null); };
  const openEdit = (server: ConfigMcpServerView) => { if (busy) return; setForm({ mode: "edit", name: server.name, renameTo: "", transport: server.transport === "http" ? "http" : "stdio", command: "", argsText: "", url: "" }); setFormError(null); };
  const closeForm = (trigger?: HTMLButtonElement) => { if (busy) return; if (trigger?.contains(document.activeElement)) pendingFocus.current = { kind: "close-form", editName: form?.mode === "edit" ? form.name : undefined }; setForm(null); setFormError(null); };
  const queue = (edit: ConfigMcpEdit, trigger?: HTMLButtonElement) => {
    if (busy) return;
    const target = normalizeName(edit.name);
    const next = edits.filter((item) => normalizeName(item.name) !== target);
    onEdits([...next, edit]);
    closeForm(trigger);
  };
  const save = (trigger?: HTMLButtonElement) => {
    if (busy || !form) return;
    const result = validateForm(mcp, edits, form);
    if (result.error) { setFormError(result.error); return; }
    if (result.edit) queue(result.edit, trigger);
  };
  const removeServer = (server: ConfigMcpServerView) => {
    if (busy) return;
    const target = normalizeName(server.name);
    const next = edits.filter((item) => normalizeName(item.name) !== target);
    onEdits([...next, { action: "remove", name: server.name }]);
    closeForm();
  };
  const transport = form?.transport ?? "stdio";
  return (
    <section className="pw-mcp" aria-labelledby="pw-config-mcp-heading" data-config-mcp="true" data-mcp-editable={mcp.editable && !mcp.structured ? "true" : "false"} data-mcp-locked-by={mcp.locked_by ?? undefined} data-mcp-structured={mcp.structured ? "true" : "false"} data-mcp-count={mcp.server_count}>
      <h3 id="pw-config-mcp-heading" className="pw-h">MCP servers <small className="pw-muted">(names and transports only)</small></h3>
      {mcp.structured ? <Callout title="MCP servers cannot be edited here" tone="warn" role="note"><p data-mcp-structured-note="true">{MCP_STRUCTURED_COPY}</p></Callout> : null}
      {!mcp.structured && lockedNote ? <Callout title="MCP server editing is locked" tone="warn" role="note"><p data-mcp-locked-note="true">{lockedNote}</p></Callout> : null}
      {!mcp.structured && !lockedNote && readOnly ? <p className="pw-muted" data-mcp-readonly-note="true">MCP server editing is read-only here.</p> : null}
      {!mcp.structured && !lockedNote && !readOnly && !editing ? <p className="pw-muted" data-mcp-edit-hint="true">Choose Edit supported profile to add, edit, rename or remove MCP servers.</p> : null}
      <div className="pw-box">
        {mcp.servers.length > 0 ? (
          <ul className="pw-mcp-list" aria-label="MCP servers" data-config-mcp-list="true">
            {mcp.servers.map((server) => (
              <li key={server.name} data-config-mcp-server={server.name} data-mcp-transport={server.transport} data-mcp-server="true">
                <b>{server.name}</b><small>{server.transport}</small>
                {canEdit ? (
                  <span className="pw-mcp-actions">
                    <button ref={(el) => { if (el) editBtnRefs.current.set(server.name, el); else editBtnRefs.current.delete(server.name); }} type="button" className="pw-link-button" data-mcp-edit={server.name} disabled={busy || server.transport === "unknown"} onClick={() => openEdit(server)}>Edit {server.name}</button>
                    <button type="button" className="pw-link-button" data-mcp-remove={server.name} disabled={busy} onClick={() => removeServer(server)}>Remove {server.name}</button>
                  </span>
                ) : null}
              </li>
            ))}
          </ul>
        ) : (
          <p className="pw-muted" data-mcp-empty="true">No MCP servers are configured in Codex config.toml.</p>
        )}
        <p className="pw-muted">{mcp.server_count} MCP server{mcp.server_count === 1 ? "" : "s"} · commands, arguments and URLs are write-only and never shown.</p>
        {canEdit && form === null ? <button ref={addBtnRef} type="button" className="pw-link-button" data-mcp-add="true" disabled={busy} onClick={(event) => openAdd(event.currentTarget)}>Add MCP server</button> : null}
      </div>
      {canEdit && form ? (
        <div className="pw-box pw-mcp-form" data-mcp-form="true" data-mcp-mode={form.mode} role="group" aria-label={form.mode === "add" ? "Add MCP server" : `Edit MCP server ${form.name}`}>
          {form.mode === "add" ? (
            <div className="pw-field">
              <label htmlFor="pw-mcp-name">MCP server name</label>
              <input ref={formInputRef} id="pw-mcp-name" data-mcp-field="name" aria-label="MCP server name" value={form.name} disabled={busy} spellCheck={false} autoComplete="off" onChange={(event) => { if (busy) return; setForm({ ...form, name: event.target.value }); setFormError(null); }} />
            </div>
          ) : (
            <>
              <p><b>Editing MCP server</b> <span className="pw-muted">{form.name} · {form.transport}</span></p>
              <div className="pw-field">
                <label htmlFor="pw-mcp-rename">New name (optional)</label>
                <input ref={formInputRef} id="pw-mcp-rename" data-mcp-field="rename_to" aria-label="New name (optional)" value={form.renameTo} disabled={busy} spellCheck={false} autoComplete="off" placeholder={`Keep ${form.name}`} onChange={(event) => { if (busy) return; setForm({ ...form, renameTo: event.target.value }); setFormError(null); }} />
              </div>
            </>
          )}
          <div className="pw-field">
            <label htmlFor="pw-mcp-transport">Transport</label>
            <select id="pw-mcp-transport" data-mcp-field="transport" aria-label="Transport" value={form.transport} disabled={busy} onChange={(event) => { if (busy) return; setForm({ ...form, transport: event.target.value as McpForm["transport"], command: "", argsText: "", url: "" }); setFormError(null); }}>
              <option value="stdio">stdio</option>
              <option value="http">http</option>
            </select>
          </div>
          {transport === "stdio" ? (
            <>
              <div className="pw-field">
                <label htmlFor="pw-mcp-command">Command</label>
                <input id="pw-mcp-command" data-mcp-field="command" aria-label="Command" value={form.command} disabled={busy} spellCheck={false} autoComplete="off" placeholder={form.mode === "edit" ? "Leave blank to keep the saved command" : "Write-only; never shown again"} onChange={(event) => { if (busy) return; setForm({ ...form, command: event.target.value }); setFormError(null); }} />
              </div>
              <div className="pw-field">
                <label htmlFor="pw-mcp-args">Arguments (one per line)</label>
                <textarea id="pw-mcp-args" data-mcp-field="args" aria-label="Arguments (one per line)" value={form.argsText} disabled={busy} spellCheck={false} rows={3} placeholder={form.mode === "edit" ? "Leave blank to keep the saved arguments" : "Write-only; never shown again"} onChange={(event) => { if (busy) return; setForm({ ...form, argsText: event.target.value }); setFormError(null); }} />
              </div>
            </>
          ) : (
            <div className="pw-field">
              <label htmlFor="pw-mcp-url">URL</label>
              <input id="pw-mcp-url" data-mcp-field="url" aria-label="URL" value={form.url} disabled={busy} spellCheck={false} autoComplete="off" placeholder={form.mode === "edit" ? "Leave blank to keep the saved URL" : "https://… (write-only; never shown again)"} onChange={(event) => { if (busy) return; setForm({ ...form, url: event.target.value }); setFormError(null); }} />
            </div>
          )}
          <p className="pw-muted" data-mcp-writeonly-note="true">Write-only fields are never prefilled or shown after saving. Leave them blank to keep the saved command, arguments or URL.</p>
          {formError ? <p className="pw-error" role="alert" data-mcp-error="true">{formError}</p> : null}
          <div className="pw-controls">
            <button type="button" className="pw-link-button" data-mcp-save="true" disabled={busy} onClick={(event) => save(event.currentTarget)}>Save server</button>
            <button type="button" className="pw-link-button" data-mcp-cancel="true" disabled={busy} onClick={(event) => closeForm(event.currentTarget)}>Cancel</button>
          </div>
        </div>
      ) : null}
      {canEdit && edits.length > 0 ? (
        <div className="pw-box" data-mcp-pending="true">
          <b>Pending MCP changes</b> <TonePill tone="wait" label="Not written" />
          <ul className="pw-mcp-list" aria-label="Pending MCP changes">
            {edits.map((edit, index) => {
              const summary = actionText(edit);
              return (
              <li key={`${edit.action}:${edit.name}:${index}`} data-mcp-pending-action={edit.action} data-mcp-pending-name={edit.name}>
                <b>{summary}</b>
                <button ref={(el) => { discardBtnRefs.current[index] = el; }} type="button" className="pw-link-button" data-mcp-discard={edit.name} aria-label={`Discard ${summary}`} disabled={busy} onClick={(event) => {
                  if (busy) return;
                  if (event.currentTarget.contains(document.activeElement)) {
                    pendingFocus.current = { kind: "discard", index, prevCount: edits.length };
                  }
                  onEdits(edits.filter((_, item) => item !== index));
                }}>Discard</button>
              </li>
              );
            })}
          </ul>
        </div>
      ) : null}
    </section>
  );
}
