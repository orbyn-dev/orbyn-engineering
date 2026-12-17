/** Round-28: Codex MCP server editing in Config ownership. Reads/renders names and transports only; command/args/url are write-only and never prefilled or echoed. */
import { useEffect, useState } from "react";
import { Callout, TonePill } from "../providerReadinessUi";

export type McpTransportView = "stdio" | "http" | "unknown";
export type McpEditTransport = "stdio" | "http";
export type McpAction = "add" | "update" | "remove";
export interface ConfigMcpServerView { name: string; transport: McpTransportView }
export interface ConfigMcpView { servers: ConfigMcpServerView[]; server_count: number; editable: boolean; locked_by?: string | null; structured: boolean }
export interface ConfigMcpEdit { action: McpAction; name: string; rename_to?: string; transport?: McpEditTransport; command?: string; args?: string[]; url?: string }
export interface ConfigMcpChange { action: McpAction; name: string; rename_to?: string; transport?: McpEditTransport; transport_before?: McpTransportView; connection_changed: boolean }

export function configMcpOf(view: unknown): ConfigMcpView | null {
  const raw = (view as { mcp?: ConfigMcpView | null } | null | undefined)?.mcp;
  return raw && Array.isArray(raw.servers) ? raw : null;
}

export const MCP_STRUCTURED_COPY = "The Codex profile's `mcp_servers` has a shape Orbyn cannot edit. Edit MCP servers in the provider's own configuration.";
const CONTROL = /[\u0000-\u001f\u007f]/;
const printable = (value: string) => !CONTROL.test(value);
const trimName = (value: string) => value.trim();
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
const renameBad = (name: string) => `Use a 1 to 120 character printable name when renaming MCP server \`${name}\`.`;
const updateNoop = () => "An MCP server update must change the name, transport, command, arguments or URL.";
const validName = (value: string) => { const text = trimName(value); return text.length >= 1 && text.length <= 120 && printable(text); };
const validUrl = (value: string) => { const text = value.trim(); return text.length >= 1 && text.length <= 2048 && /^https?:\/\/\S+$/.test(text) && printable(text); };

/** Effective servers after applying queued edits (names/transports only); used for collision and count checks. */
export function effectiveMcpServers(servers: readonly ConfigMcpServerView[], edits: readonly ConfigMcpEdit[]): Map<string, McpTransportView> {
  const map = new Map<string, McpTransportView>(servers.map((server) => [server.name, server.transport]));
  for (const edit of edits) {
    if (edit.action === "remove") { map.delete(edit.name); continue; }
    if (edit.action === "add") { map.set(edit.name, edit.transport ?? "stdio"); continue; }
    const before = map.get(edit.name);
    if (before === undefined) continue;
    map.delete(edit.name);
    map.set(edit.rename_to ?? edit.name, edit.transport ?? before);
  }
  return map;
}

interface McpForm { mode: "add" | "edit"; name: string; renameTo: string; transport: "" | McpEditTransport; command: string; argsText: string; url: string }

function parseArgs(text: string): string[] { return text.split(/\r?\n/).map((line) => line.trim()).filter((line) => line.length > 0); }

function validateForm(mcp: ConfigMcpView, edits: readonly ConfigMcpEdit[], form: McpForm): { edit?: ConfigMcpEdit; error?: string } {
  const isAdd = form.mode === "add";
  const existing = effectiveMcpServers(mcp.servers, edits);
  const name = isAdd ? trimName(form.name) : form.name;
  if (isAdd && !validName(form.name)) return { error: nameError() };
  if (isAdd && existing.has(name)) return { error: alreadyExists(name) };
  if (isAdd && existing.size >= 64) return { error: maxServers() };
  const rename = trimName(form.renameTo);
  const renamed = !isAdd && rename !== "" && rename !== name;
  if (renamed) {
    if (!validName(rename)) return { error: renameBad(name) };
    const withoutSelf = new Map(existing);
    withoutSelf.delete(name);
    if (withoutSelf.has(rename)) return { error: alreadyExists(rename) };
  }
  const beforeTransport: McpTransportView = isAdd ? "unknown" : (mcp.servers.find((server) => server.name === name)?.transport ?? "unknown");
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
    if (transportChanged || isAdd) {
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
  if (transportChanged || isAdd) {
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
      <table className="pw-table" aria-label="MCP server changes">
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
                <td>{transport}</td>
                <td>{change.action === "add" ? "Add" : change.action === "update" ? "Update" : "Remove"}</td>
                <td>{connection}</td>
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

export function ConfigMcpSection({ mcp, editing, readOnly, edits, onEdits, onError }: {
  mcp: ConfigMcpView | null;
  editing: boolean;
  readOnly: boolean;
  edits: readonly ConfigMcpEdit[];
  onEdits(next: ConfigMcpEdit[]): void;
  onError(message: string | null): void;
}) {
  const [form, setForm] = useState<McpForm | null>(null);
  const [formError, setFormError] = useState<string | null>(null);
  useEffect(() => { onError(formError); }, [formError, onError]);
  useEffect(() => { if (edits.length === 0 && form === null) setFormError(null); }, [edits.length, form]);
  if (!mcp) return null;
  const canEdit = editing && !readOnly && mcp.editable && !mcp.structured;
  const lockedNote = mcp.locked_by ? `${mcp.locked_by} lock \`mcp_servers\`. Orbyn cannot change it here.` : null;
  const openAdd = () => { setForm({ mode: "add", name: "", renameTo: "", transport: "stdio", command: "", argsText: "", url: "" }); setFormError(null); };
  const openEdit = (server: ConfigMcpServerView) => { setForm({ mode: "edit", name: server.name, renameTo: "", transport: server.transport === "http" ? "http" : "stdio", command: "", argsText: "", url: "" }); setFormError(null); };
  const closeForm = () => { setForm(null); setFormError(null); };
  const queue = (edit: ConfigMcpEdit) => {
    const next = edits.filter((item) => item.name !== edit.name && !(edit.action === "update" && item.name === edit.rename_to));
    onEdits([...next, edit]);
    closeForm();
  };
  const save = () => {
    if (!form) return;
    const result = validateForm(mcp, edits, form);
    if (result.error) { setFormError(result.error); return; }
    if (result.edit) queue(result.edit);
  };
  const removeServer = (server: ConfigMcpServerView) => {
    const next = edits.filter((item) => item.name !== server.name);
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
                    <button type="button" className="pw-link-button" data-mcp-edit={server.name} disabled={server.transport === "unknown"} onClick={() => openEdit(server)}>Edit {server.name}</button>
                    <button type="button" className="pw-link-button" data-mcp-remove={server.name} onClick={() => removeServer(server)}>Remove {server.name}</button>
                  </span>
                ) : null}
              </li>
            ))}
          </ul>
        ) : (
          <p className="pw-muted" data-mcp-empty="true">No MCP servers are configured in Codex config.toml.</p>
        )}
        <p className="pw-muted">{mcp.server_count} MCP server{mcp.server_count === 1 ? "" : "s"} · commands, arguments and URLs are write-only and never shown.</p>
        {canEdit && form === null ? <button type="button" className="pw-link-button" data-mcp-add="true" onClick={openAdd}>Add MCP server</button> : null}
      </div>
      {canEdit && form ? (
        <div className="pw-box pw-mcp-form" data-mcp-form="true" data-mcp-mode={form.mode} role="group" aria-label={form.mode === "add" ? "Add MCP server" : `Edit MCP server ${form.name}`}>
          {form.mode === "add" ? (
            <div className="pw-field">
              <label htmlFor="pw-mcp-name">MCP server name</label>
              <input id="pw-mcp-name" data-mcp-field="name" aria-label="MCP server name" value={form.name} spellCheck={false} autoComplete="off" onChange={(event) => { setForm({ ...form, name: event.target.value }); setFormError(null); }} />
            </div>
          ) : (
            <>
              <p><b>Editing MCP server</b> <span className="pw-muted">{form.name} · {form.transport}</span></p>
              <div className="pw-field">
                <label htmlFor="pw-mcp-rename">New name (optional)</label>
                <input id="pw-mcp-rename" data-mcp-field="rename_to" aria-label="New name (optional)" value={form.renameTo} spellCheck={false} autoComplete="off" placeholder={`Keep ${form.name}`} onChange={(event) => { setForm({ ...form, renameTo: event.target.value }); setFormError(null); }} />
              </div>
            </>
          )}
          <div className="pw-field">
            <label htmlFor="pw-mcp-transport">Transport</label>
            <select id="pw-mcp-transport" data-mcp-field="transport" aria-label="Transport" value={form.transport} onChange={(event) => { setForm({ ...form, transport: event.target.value as McpForm["transport"], command: "", argsText: "", url: "" }); setFormError(null); }}>
              {form.mode === "add" && form.transport === "" ? <option value="">Choose transport</option> : null}
              <option value="stdio">stdio</option>
              <option value="http">http</option>
            </select>
          </div>
          {transport === "stdio" ? (
            <>
              <div className="pw-field">
                <label htmlFor="pw-mcp-command">Command</label>
                <input id="pw-mcp-command" data-mcp-field="command" aria-label="Command" value={form.command} spellCheck={false} autoComplete="off" placeholder={form.mode === "edit" ? "Leave blank to keep the saved command" : "Write-only; never shown again"} onChange={(event) => { setForm({ ...form, command: event.target.value }); setFormError(null); }} />
              </div>
              <div className="pw-field">
                <label htmlFor="pw-mcp-args">Arguments (one per line)</label>
                <textarea id="pw-mcp-args" data-mcp-field="args" aria-label="Arguments (one per line)" value={form.argsText} spellCheck={false} rows={3} placeholder={form.mode === "edit" ? "Leave blank to keep the saved arguments" : "Write-only; never shown again"} onChange={(event) => { setForm({ ...form, argsText: event.target.value }); setFormError(null); }} />
              </div>
            </>
          ) : (
            <div className="pw-field">
              <label htmlFor="pw-mcp-url">URL</label>
              <input id="pw-mcp-url" data-mcp-field="url" aria-label="URL" value={form.url} spellCheck={false} autoComplete="off" placeholder={form.mode === "edit" ? "Leave blank to keep the saved URL" : "https://… (write-only; never shown again)"} onChange={(event) => { setForm({ ...form, url: event.target.value }); setFormError(null); }} />
            </div>
          )}
          <p className="pw-muted" data-mcp-writeonly-note="true">Write-only fields are never prefilled or shown after saving. Leave them blank to keep the saved command, arguments or URL.</p>
          {formError ? <p className="pw-error" role="alert" data-mcp-error="true">{formError}</p> : null}
          <div className="pw-controls">
            <button type="button" className="pw-link-button" data-mcp-save="true" onClick={save}>Save server</button>
            <button type="button" className="pw-link-button" data-mcp-cancel="true" onClick={closeForm}>Cancel</button>
          </div>
        </div>
      ) : null}
      {canEdit && edits.length > 0 ? (
        <div className="pw-box" data-mcp-pending="true">
          <b>Pending MCP changes</b> <TonePill tone="wait" label="Not written" />
          <ul className="pw-mcp-list" aria-label="Pending MCP changes">
            {edits.map((edit, index) => (
              <li key={`${edit.action}:${edit.name}:${index}`} data-mcp-pending-action={edit.action} data-mcp-pending-name={edit.name}>
                <b>{actionText(edit)}</b>
                <button type="button" className="pw-link-button" data-mcp-discard={edit.name} onClick={() => onEdits(edits.filter((_, item) => item !== index))}>Discard</button>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </section>
  );
}
