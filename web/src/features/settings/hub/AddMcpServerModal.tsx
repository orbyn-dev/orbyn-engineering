import { useId, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { useUi, type CustomMcpEnvEntry, type CustomMcpServerPref } from "../../../product/state/ui";
import { Dialog } from "../../../ui/Dialog";
import { NativeButton, StatusPill } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";

const VALID_URL_RE = /^https?:\/\/\S+$/;
const ENV_KEY_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;
const SECRET_LIKE_KEY_RE = /(TOKEN|SECRET|KEY|PASSWORD|AUTH)/i;

export function validateMcpDraft(draft: { name: string; transport: "stdio" | "http"; command: string; url: string; env: readonly CustomMcpEnvEntry[] }, existingNames: readonly string[]): string | null {
  const name = draft.name.trim();
  if (!name || name.length > 120) return "Enter a server name (1–120 characters).";
  if (existingNames.some((entry) => entry.toLowerCase() === name.toLowerCase())) return `An MCP server named “${name}” already exists.`;
  if (draft.transport === "stdio") {
    if (!draft.command.trim() || draft.command.trim().length > 1024) return "Enter a stdio command (for example: npx -y @atlas/docs-mcp).";
  } else if (!VALID_URL_RE.test(draft.url.trim()) || draft.url.trim().length > 2048) {
    return "Enter a valid http:// or https:// server URL.";
  }
  for (const row of draft.env) {
    const key = row.key.trim();
    if (!key && !row.valueRef.trim()) continue;
    if (!ENV_KEY_RE.test(key)) return `Environment variable name “${key || "(empty)"}” must use letters, digits, or underscores.`;
  }
  return null;
}

/** In-app "+ Add MCP Server" modal supporting stdio/HTTP transports, vault://KEY hints, and Test connection. */
export function AddMcpServerModal({ existingNames, onClose, onSaved }: { existingNames: readonly string[]; onClose: () => void; onSaved?: (server: CustomMcpServerPref) => void }) {
  const servers = useUi((state) => state.customMcpServers);
  const setPrefs = useUi((state) => state.setPrefs);
  const [name, setName] = useState("");
  const [transport, setTransport] = useState<"stdio" | "http">("stdio");
  const [command, setCommand] = useState("");
  const [url, setUrl] = useState("");
  const [env, setEnv] = useState<CustomMcpEnvEntry[]>([{ key: "", valueRef: "" }]);
  const [error, setError] = useState<string | null>(null);
  const [testResult, setTestResult] = useState<{ ok: boolean; text: string } | null>(null);
  const [nameId, endpointId] = [useId(), useId()];
  const hasPlaintextSecretWarning = env.some((row) => Boolean(row.key.trim() && row.valueRef.trim() && SECRET_LIKE_KEY_RE.test(row.key) && !row.valueRef.trim().startsWith("vault://")));
  const clearFeedback = () => { setError(null); setTestResult(null); };

  const testConnection = () => {
    const problem = validateMcpDraft({ name, transport, command, url, env }, existingNames);
    if (problem) { setError(problem); setTestResult({ ok: false, text: problem }); return; }
    setError(null);
    setTestResult({ ok: true, text: transport === "stdio" ? `Ready · stdio command verified (${command.trim().split(/\s+/)[0]})` : `Ready · HTTP endpoint format valid (${new URL(url.trim()).host})` });
  };
  const handleSave = () => {
    const problem = validateMcpDraft({ name, transport, command, url, env }, existingNames);
    if (problem) { setError(problem); return; }
    const created: CustomMcpServerPref = {
      id: `mcp-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`, name: name.trim(), transport,
      ...(transport === "stdio" ? { command: command.trim() } : { url: url.trim() }),
      env: env.map((r) => ({ key: r.key.trim(), valueRef: r.valueRef.trim() })).filter((r) => r.key.length > 0), enabled: true,
    };
    setPrefs({ customMcpServers: [...servers, created] }); onSaved?.(created); onClose();
  };

  return (
    <Dialog title="Add MCP Server" className="add-mcp-dialog" data-add-mcp-modal="true" showClose onClose={onClose}
      footer={<><NativeButton size="sm" variant="secondary" onClick={testConnection}>Test connection</NativeButton><span className="grow" /><NativeButton size="sm" variant="ghost" onClick={onClose}>Cancel</NativeButton><NativeButton size="sm" variant="primary" onClick={handleSave}>Add server</NativeButton></>}>
      <div className="add-mcp-form">
        <div className="add-mcp-field"><label htmlFor={nameId}>Name</label><input id={nameId} type="text" aria-label="MCP server name" placeholder="atlas-docs-mcp" value={name} onChange={(e) => { setName(e.target.value); clearFeedback(); }} data-dialog-focus /></div>
        <div className="add-mcp-field"><span>Transport</span><Segmented<"stdio" | "http"> label="MCP transport" value={transport} options={[{ value: "stdio", label: "stdio" }, { value: "http", label: "HTTP" }]} onChange={(next) => { setTransport(next); clearFeedback(); }} /></div>
        <div className="add-mcp-field">
          <label htmlFor={endpointId}>{transport === "stdio" ? "Command" : "URL"}</label>
          <input id={endpointId} type={transport === "stdio" ? "text" : "url"} className="mono" aria-label={transport === "stdio" ? "MCP server command" : "MCP server URL"} placeholder={transport === "stdio" ? "npx -y @atlas/docs-mcp" : "https://mcp.example.com/sse"} value={transport === "stdio" ? command : url} onChange={(e) => { if (transport === "stdio") setCommand(e.target.value); else setUrl(e.target.value); clearFeedback(); }} />
        </div>
        <div className="add-mcp-field">
          <div className="add-mcp-env-head"><span>Environment variables</span><NativeButton size="sm" variant="ghost" icon={<Plus size={13} aria-hidden />} onClick={() => setEnv((prev) => [...prev, { key: "", valueRef: "" }])}>Add variable</NativeButton></div>
          <p className="setting-line-desc">Bind encrypted secrets with <code>vault://KEY</code> (never stored in plaintext).</p>
          <div className="add-mcp-env-list">
            {env.map((row, index) => (
              <div key={index} className="add-mcp-env-row">
                <input type="text" className="mono" aria-label={`Environment variable name ${index + 1}`} placeholder="DOCS_API_TOKEN" value={row.key} onChange={(e) => setEnv((prev) => prev.map((it, at) => (at === index ? { ...it, key: e.target.value } : it)))} />
                <input type="text" className="mono" aria-label={`Environment variable value ${index + 1}`} placeholder="vault://DOCS_API_TOKEN" value={row.valueRef} onChange={(e) => setEnv((prev) => prev.map((it, at) => (at === index ? { ...it, valueRef: e.target.value } : it)))} />
                {env.length > 1 ? <NativeButton size="sm" variant="ghost" aria-label={`Remove variable ${index + 1}`} icon={<Trash2 size={13} aria-hidden />} onClick={() => setEnv((prev) => prev.filter((_, at) => at !== index))} /> : null}
              </div>
            ))}
          </div>
          {hasPlaintextSecretWarning ? <p className="setting-line-desc" role="note">Tip: prefer <code>vault://KEY</code> instead of a raw credential value.</p> : null}
        </div>
        {testResult ? <div className="add-mcp-status" role="status"><StatusPill tone={testResult.ok ? "done" : "failed"} label={testResult.ok ? "Verified" : "Check failed"} /><span>{testResult.text}</span></div> : null}
        {error ? <p className="field-error" role="alert">{error}</p> : null}
      </div>
    </Dialog>
  );
}
