import { Check, Copy, Eye, EyeOff, Lock, Pencil, Plus, Search, Trash2 } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import type { VaultItemCategory } from "../../../generated/VaultItemCategory";
import type { VaultItemSummary } from "../../../generated/VaultItemSummary";
import type { VaultListResponse } from "../../../generated/VaultListResponse";
import type { VaultStorageBackend } from "../../../generated/VaultStorageBackend";
import { isAbortError, toFailure, useAsync } from "../../../lib/useAsync";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Button, IconButton } from "../../../ui/controls";
import { tabKeys } from "../../../ui/tabKeys";
import { deleteVaultItem, listVaultItems, revealVaultItem } from "../api";
import { SettingsBanner } from "../rows/SettingsBanner";
import { SecretsSection } from "./SecretsSection";
import { VaultItemDialog } from "./VaultItemDialog";
import "./Vault.css";

type CategoryFilter = "all" | VaultItemCategory;
const TABS: readonly { id: CategoryFilter; label: string }[] = [
  { id: "all", label: "All" }, { id: "env_secret", label: "Env secrets" }, { id: "api_token", label: "API tokens" }, { id: "login", label: "Logins" }, { id: "contact_info", label: "Contact info" },
];
const CAT_LABELS: Record<VaultItemCategory, string> = { env_secret: "Env secrets", api_token: "API tokens", login: "Logins", contact_info: "Contact info" };
const BACKENDS: Record<VaultStorageBackend, string> = { keychain: "Local Keychain", local_keyfile: "Local Keyfile (0600)", memory: "Local Memory" };

/** Settings › Vault & Redaction (#4638, frame `overhaul-settings-vault-bot`). */
export function VaultSection() {
  const read = useAsync("settings-vault", (signal) => listVaultItems("all", signal), { keep: true });
  const [override, setOverride] = useState<VaultListResponse | null>(null);
  const [category, setCategory] = useState<CategoryFilter>("all");
  const [query, setQuery] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [dialog, setDialog] = useState<{ editing: VaultItemSummary | null } | null>(null);
  const [removing, setRemoving] = useState<VaultItemSummary | null>(null);
  const [revealed, setRevealed] = useState<Record<string, string>>({});
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const hideTimers = useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map());
  const revealGen = useRef<Map<string, number>>(new Map());
  const revealControllers = useRef<Map<string, AbortController>>(new Map());
  const copyTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const copyGen = useRef(0);
  const copyController = useRef<AbortController | null>(null);
  const copyItemId = useRef<string | null>(null);
  const mountedRef = useRef(true);
  const redactionRef = useRef<HTMLDetailsElement>(null);
  const data = override ?? read.data;
  const items = useMemo(() => data?.items ?? [], [data]);
  useEffect(() => {
    mountedRef.current = true;
    const timers = hideTimers.current, controllers = revealControllers.current;
    const node = redactionRef.current, open = () => { if (node) node.open = true; };
    node?.addEventListener("reveal-setting", open);
    return () => {
      mountedRef.current = false;
      node?.removeEventListener("reveal-setting", open);
      for (const t of timers.values()) clearTimeout(t);
      timers.clear();
      for (const c of controllers.values()) c.abort();
      controllers.clear();
      copyGen.current += 1;
      copyController.current?.abort();
      clearCopyRequest();
      if (copyTimer.current) { clearTimeout(copyTimer.current); copyTimer.current = null; }
    };
  }, []);
  const counts = useMemo(() => {
    const m: Record<CategoryFilter, number> = { all: items.length, env_secret: 0, api_token: 0, login: 0, contact_info: 0 };
    for (const i of items) m[i.category] += 1;
    return m;
  }, [items]);
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return items.filter((i) => (category === "all" || i.category === category) && (!q || [i.name, i.env_var_name, i.username_or_hint, i.url_or_scope, CAT_LABELS[i.category]].some((v) => v?.toLowerCase().includes(q))));
  }, [items, category, query]);
  const hide = (id: string) => {
    revealGen.current.set(id, (revealGen.current.get(id) ?? 0) + 1);
    revealControllers.current.get(id)?.abort();
    revealControllers.current.delete(id);
    clearTimeout(hideTimers.current.get(id));
    hideTimers.current.delete(id);
    if (!mountedRef.current) return;
    setRevealed((prev) => { if (!(id in prev)) return prev; const next = { ...prev }; delete next[id]; return next; });
  };
  const clearCopyRequest = (onlyToken?: number) => {
    if (onlyToken !== undefined && copyGen.current !== onlyToken) return;
    copyController.current = null;
    copyItemId.current = null;
  };
  const cancelPendingCopy = (id: string) => {
    if (copyItemId.current !== id) return;
    copyGen.current += 1;
    copyController.current?.abort();
    clearCopyRequest();
  };
  const toggleReveal = async (item: VaultItemSummary) => {
    if (item.id in revealed) return hide(item.id);
    if (revealControllers.current.has(item.id)) return;
    setError(null);
    const gen = revealGen.current.get(item.id) ?? 0;
    const controller = new AbortController();
    revealControllers.current.set(item.id, controller);
    try {
      const res = await revealVaultItem(item.id, controller.signal);
      if (revealControllers.current.get(item.id) === controller) revealControllers.current.delete(item.id);
      if (!mountedRef.current || (revealGen.current.get(item.id) ?? 0) !== gen) return;
      setRevealed((prev) => ({ ...prev, [item.id]: res.secret_value }));
      clearTimeout(hideTimers.current.get(item.id));
      hideTimers.current.set(item.id, setTimeout(() => {
        if (mountedRef.current && (revealGen.current.get(item.id) ?? 0) === gen) hide(item.id);
      }, 15_000));
    } catch (f) {
      if (revealControllers.current.get(item.id) === controller) revealControllers.current.delete(item.id);
      if (!mountedRef.current || (revealGen.current.get(item.id) ?? 0) !== gen || isAbortError(f)) return;
      setError(toFailure(f).message);
    }
  };
  const copySecret = async (item: VaultItemSummary) => {
    setError(null);
    const token = ++copyGen.current;
    copyController.current?.abort();
    clearCopyRequest();
    if (copyTimer.current) { clearTimeout(copyTimer.current); copyTimer.current = null; }
    setCopiedId(null);
    if (!navigator.clipboard?.writeText) { setError("Clipboard is unavailable in this browser."); return; }
    const controller = new AbortController();
    copyController.current = controller;
    copyItemId.current = item.id;
    try {
      const text = item.id in revealed ? revealed[item.id]! : (await revealVaultItem(item.id, controller.signal)).secret_value;
      if (copyController.current === controller) copyController.current = null;
      if (!mountedRef.current || copyGen.current !== token) return;
      await navigator.clipboard.writeText(text);
      if (!mountedRef.current || copyGen.current !== token) return;
      clearCopyRequest(token);
      setCopiedId(item.id);
      copyTimer.current = setTimeout(() => {
        if (mountedRef.current && copyGen.current === token) setCopiedId(null);
      }, 2000);
    } catch (f) {
      clearCopyRequest(token);
      if (!mountedRef.current || copyGen.current !== token || isAbortError(f)) return;
      setError(toFailure(f).message);
    }
  };
  const onSaved = (saved: VaultItemSummary) => {
    hide(saved.id);
    cancelPendingCopy(saved.id);
    setOverride((prev) => {
      const base = prev ?? read.data ?? { items: [], backend: "keychain" as const, cipher: "XChaCha20-Poly1305" };
      const next = base.items.some((i) => i.id === saved.id) ? base.items.map((i) => (i.id === saved.id ? saved : i)) : [saved, ...base.items];
      return { ...base, items: next };
    });
  };
  const onDelete = async (item: VaultItemSummary) => {
    setError(null);
    try {
      await deleteVaultItem(item.id);
      hide(item.id);
      cancelPendingCopy(item.id);
      setOverride((prev) => { const base = prev ?? read.data; return base ? { ...base, items: base.items.filter((e) => e.id !== item.id) } : prev; });
    } catch (f) { if (mountedRef.current) setError(toFailure(f).message); throw f; }
  };
  return (
    <>
      <section id="secrets-vault" tabIndex={-1} className="vault-section" aria-label="Local encrypted Vault" data-vault-panel="encrypted">
        {data ? <div className="vault-head">
          <div className="vault-head-title">
            <span className="vault-badge"><Lock size={12} aria-hidden /><span>{data.cipher} · {BACKENDS[data.backend]}</span></span>
          </div>
          {items.length > 0 ? (
            <Button tone="primary" small icon={<Plus size={13} aria-hidden />} onClick={() => setDialog({ editing: null })}>Add item</Button>
          ) : null}
        </div> : null}
        {data ? <p className="vault-subtitle">Orbyn stores secrets encrypted on this device. Open Redaction rules to choose which values to mask.</p> : null}
        {error ? <SettingsBanner tone="err">{error}</SettingsBanner> : null}
        {read.error && !data ? <SettingsBanner tone="err" actions={<Button small onClick={read.reload}>Try again</Button>}>Vault could not be read. {read.error.message}</SettingsBanner> : null}
        {items.length > 0 ? (
          <div className="vault-controls">
            <div className="vault-tabs" role="tablist" aria-label="Vault categories" data-vault-categories="5" onKeyDown={(event) => tabKeys(event, (at) => setCategory(TABS[at]?.id ?? "all"))}>{TABS.map((t) => <button key={t.id} type="button" role="tab" aria-selected={category === t.id} tabIndex={category === t.id ? 0 : -1} className="vault-tab" onClick={() => setCategory(t.id)}><span>{t.label}</span><span className="vault-tab-count">{counts[t.id]}</span></button>)}</div>
            <div className="vault-search"><Search size={13} className="vault-search-icon" aria-hidden /><input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Filter vault items…" aria-label="Filter vault items" /></div>
          </div>
        ) : null}
        {!data ? (read.error ? null : <p className="muted" role="status">Loading…</p>) : filtered.length === 0 ? (
          items.length === 0 ? (
            <div className="vault-empty">
              <p className="vault-empty-text">No saved secrets yet.</p>
              <Button tone="primary" small icon={<Plus size={13} aria-hidden />} onClick={() => setDialog({ editing: null })}>Add item</Button>
            </div>
          ) : (
            <div className="vault-empty">No matching vault items.</div>
          )
        ) : (
          <div className="vault-table-wrap"><table className="vault-table">
            <thead><tr><th>Name</th><th>Category</th><th>Value</th><th aria-label="Actions" /></tr></thead>
            <tbody>{filtered.map((item) => {
              const shown = revealed[item.id], isShown = shown !== undefined;
              const sub = [item.env_var_name && item.env_var_name !== item.name ? item.name : null, item.url_or_scope ?? null].filter(Boolean).join(" · ");
              return (
                <tr key={item.id}>
                  <td><div className="vault-name-cell"><span className={item.env_var_name ? "vault-item-name vault-mono" : "vault-item-name"}>{item.env_var_name ?? item.name}</span>{sub ? <span className="vault-item-sub">{sub}</span> : null}</div></td>
                  <td>{CAT_LABELS[item.category]}</td>
                  <td><span className="vault-value-cell">{item.username_or_hint ? <span>{item.username_or_hint} ·</span> : null}{isShown ? <span className="vault-mono vault-revealed" data-vault-revealed={item.id}>{shown}</span> : <span className="vault-mono">{item.masked_preview}</span>}</span></td>
                  <td><div className="vault-actions"><Button small onClick={() => void toggleReveal(item)} aria-label={isShown ? `Hide ${item.name}` : `Reveal ${item.name}`}>{isShown ? <EyeOff size={13} aria-hidden /> : <Eye size={13} aria-hidden />}<span>{isShown ? "Hide" : "Reveal"}</span></Button><Button small onClick={() => void copySecret(item)} aria-label={`Copy ${item.name}`}>{copiedId === item.id ? <Check size={13} aria-hidden /> : <Copy size={13} aria-hidden />}<span>{copiedId === item.id ? "Copied" : "Copy"}</span></Button><IconButton label={`Edit ${item.name}`} onClick={() => setDialog({ editing: item })}><Pencil size={13} aria-hidden /></IconButton><IconButton label={`Delete ${item.name}`} onClick={() => setRemoving(item)}><Trash2 size={13} aria-hidden /></IconButton></div></td>
                </tr>
              );
            })}</tbody>
          </table></div>
        )}
      </section>
      <details ref={redactionRef} className="secrets-disclosure vault-redaction-disclosure"><summary>Redaction rules</summary><div className="vault-redaction-body"><SecretsSection /></div></details>
      {dialog ? <VaultItemDialog editing={dialog.editing} defaultCategory={category === "all" ? "env_secret" : category} onSaved={onSaved} onClose={() => setDialog(null)} /> : null}
      {removing ? <ConfirmDialog title={`Delete ${removing.name}?`} confirmLabel="Delete" tone="danger" cancelFocus onConfirm={() => onDelete(removing)} onClose={() => setRemoving(null)}><p>This encrypted value will be permanently removed from your local Vault and will no longer be injected or scrubbed automatically.</p></ConfirmDialog> : null}
    </>
  );
}
