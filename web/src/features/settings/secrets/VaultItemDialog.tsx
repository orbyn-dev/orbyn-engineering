import { Eye, EyeOff } from "lucide-react";
import { useState, type FormEvent } from "react";
import type { VaultItemCategory } from "../../../generated/VaultItemCategory";
import type { VaultItemSummary } from "../../../generated/VaultItemSummary";
import { toFailure } from "../../../lib/useAsync";
import { Dialog } from "../../../ui/Dialog";
import { Button, Field, IconButton } from "../../../ui/controls";
import { createVaultItem, updateVaultItem } from "../api";
import { SettingsBanner } from "../rows/SettingsBanner";

const CATEGORIES: readonly { value: VaultItemCategory; label: string }[] = [
  { value: "env_secret", label: "Env secrets" }, { value: "api_token", label: "API tokens" }, { value: "login", label: "Logins" }, { value: "contact_info", label: "Contact info" },
];

export function VaultItemDialog({ editing, defaultCategory, onSaved, onClose }: {
  editing: VaultItemSummary | null; defaultCategory: VaultItemCategory; onSaved(item: VaultItemSummary): void; onClose(): void;
}) {
  const [category, setCategory] = useState<VaultItemCategory>(editing?.category ?? defaultCategory);
  const [name, setName] = useState(editing?.name ?? "");
  const [envVarName, setEnvVarName] = useState(editing?.env_var_name ?? "");
  const [usernameOrHint, setUsernameOrHint] = useState(editing?.username_or_hint ?? "");
  const [urlOrScope, setUrlOrScope] = useState(editing?.url_or_scope ?? "");
  const [secretValue, setSecretValue] = useState("");
  const [showSecret, setShowSecret] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const isEnv = category === "env_secret" || category === "api_token";
  const canSubmit = name.trim().length > 0 && (editing !== null || secretValue.length > 0);

  const handleSubmit = async (event?: FormEvent) => {
    event?.preventDefault();
    if (!canSubmit || busy) return;
    setBusy(true);
    setError(null);
    try {
      const saved = editing
        ? await updateVaultItem(editing.id, { name: name.trim(), category, env_var_name: isEnv ? envVarName.trim() : "", username_or_hint: usernameOrHint.trim(), url_or_scope: urlOrScope.trim(), ...(secretValue ? { secret_value: secretValue } : {}) })
        : await createVaultItem({ name: name.trim(), category, secret_value: secretValue, ...(isEnv && envVarName.trim() ? { env_var_name: envVarName.trim() } : {}), ...(usernameOrHint.trim() ? { username_or_hint: usernameOrHint.trim() } : {}), ...(urlOrScope.trim() ? { url_or_scope: urlOrScope.trim() } : {}) });
      onSaved(saved);
      onClose();
    } catch (f) { setError(toFailure(f).message); } finally { setBusy(false); }
  };

  return (
    <Dialog title={editing ? `Edit ${editing.name}` : "Add vault item"} onClose={onClose} busy={busy} footer={<><Button onClick={onClose} disabled={busy}>Cancel</Button><Button tone="primary" disabled={!canSubmit || busy} onClick={() => void handleSubmit()}>{busy ? "Saving…" : editing ? "Save changes" : "Encrypt & save"}</Button></>}>
      <form className="vault-dialog-grid" onSubmit={(e) => void handleSubmit(e)}>
        {error ? <SettingsBanner tone="err">{error}</SettingsBanner> : null}
        <Field label="Category">{(p) => <select {...p} className="input" value={category} onChange={(e) => setCategory(e.target.value as VaultItemCategory)} disabled={busy}>{CATEGORIES.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}</select>}</Field>
        <Field label="Name">{(p) => <input {...p} className="input" type="text" value={name} onChange={(e) => setName(e.target.value)} placeholder={isEnv ? "OpenAI API key" : category === "login" ? "staging.atlas.test" : "Release contact"} maxLength={120} autoFocus disabled={busy} />}</Field>
        {isEnv ? <Field label="Env var key (optional)" hint="Injected into approved workflow runs (e.g. OPENAI_API_KEY).">{(p) => <input {...p} className="input vault-mono" type="text" value={envVarName} onChange={(e) => setEnvVarName(e.target.value.toUpperCase())} placeholder="OPENAI_API_KEY" maxLength={128} disabled={busy} />}</Field>
          : <Field label={category === "login" ? "Username or email (optional)" : "Label or note (optional)"}>{(p) => <input {...p} className="input" type="text" value={usernameOrHint} onChange={(e) => setUsernameOrHint(e.target.value)} placeholder={category === "login" ? "qa-bot" : "Atlas Release Bot"} maxLength={256} disabled={busy} />}</Field>}
        <Field label={editing ? "New secret value (leave blank to keep current)" : "Secret value"} hint="Encrypted locally with XChaCha20-Poly1305 and scrubbed automatically from logs and outputs.">{(p) => <div className="vault-secret-input-wrap"><input {...p} className="input vault-mono" type={showSecret ? "text" : "password"} value={secretValue} onChange={(e) => setSecretValue(e.target.value)} placeholder={editing ? editing.masked_preview : "Paste secret value"} autoComplete="off" spellCheck={false} disabled={busy} /><IconButton label={showSecret ? "Hide secret input" : "Show secret input"} onClick={() => setShowSecret((prev) => !prev)}>{showSecret ? <EyeOff size={14} aria-hidden /> : <Eye size={14} aria-hidden />}</IconButton></div>}</Field>
        <Field label="Scope or URL (optional)">{(p) => <input {...p} className="input" type="text" value={urlOrScope} onChange={(e) => setUrlOrScope(e.target.value)} placeholder="https://api.example.com or project scope" maxLength={256} disabled={busy} />}</Field>
      </form>
    </Dialog>
  );
}
