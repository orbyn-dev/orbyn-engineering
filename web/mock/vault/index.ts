/** In-memory mock for `/api/vault/items` (#4638); list/create/update return masked previews only. */
import type { VaultCreateItemInput } from "../../src/generated/VaultCreateItemInput.ts";
import type { VaultItemCategory } from "../../src/generated/VaultItemCategory.ts";
import type { VaultItemSummary } from "../../src/generated/VaultItemSummary.ts";
import type { VaultListResponse } from "../../src/generated/VaultListResponse.ts";
import type { VaultRevealResponse } from "../../src/generated/VaultRevealResponse.ts";
import type { VaultUpdateItemInput } from "../../src/generated/VaultUpdateItemInput.ts";
import type { MockResponse } from "../api.ts";

interface Stored { id: string; name: string; category: VaultItemCategory; env_var_name?: string; username_or_hint?: string; url_or_scope?: string; project_id?: string; secret_value: string; created_at: string; updated_at: string }
const CATS = new Set<VaultItemCategory>(["env_secret", "api_token", "login", "contact_info"]);
const ENV_RE = /^[A-Z_][A-Z0-9_]*$/;
const mask = (s: string) => { const c = [...s]; return c.length >= 8 ? `••••${c.slice(-4).join("")}` : "••••"; };
const err = (status: number, code: string, message: string): MockResponse => ({ status, body: { code, message } });
const opt = (v: string | undefined) => v?.trim() || undefined;
const summary = (i: Stored): VaultItemSummary => ({
  id: i.id, name: i.name, category: i.category, masked_preview: mask(i.secret_value), created_at: i.created_at, updated_at: i.updated_at,
  ...(i.env_var_name ? { env_var_name: i.env_var_name } : {}), ...(i.username_or_hint ? { username_or_hint: i.username_or_hint } : {}),
  ...(i.url_or_scope ? { url_or_scope: i.url_or_scope } : {}), ...(i.project_id ? { project_id: i.project_id } : {}),
});

export function createVaultMock() {
  let nextId = 1, items: Stored[] = [];
  const reset = () => { nextId = 1; items = []; };
  const handle = (method: string, pathname: string, body: unknown, query: URLSearchParams): MockResponse => {
    if (method === "GET" && pathname === "/api/vault/items") {
      const cat = query.get("category"), list = cat && cat !== "all" ? items.filter((i) => i.category === cat) : items;
      return { status: 200, body: { items: list.map(summary), backend: "keychain", cipher: "XChaCha20-Poly1305" } satisfies VaultListResponse };
    }
    if (method === "POST" && pathname === "/api/vault/items") {
      const inp = (body ?? {}) as Partial<VaultCreateItemInput>, name = String(inp.name ?? "").trim(), secret = String(inp.secret_value ?? ""), env = opt(inp.env_var_name);
      if (!name) return err(400, "invalid", "name: enter a name for this item.");
      if (!inp.category || !CATS.has(inp.category)) return err(400, "invalid", "category: invalid vault category.");
      if (!secret) return err(400, "invalid", "secret_value: enter a value to encrypt.");
      if (env && !ENV_RE.test(env)) return err(400, "invalid", "env_var_name: use an uppercase POSIX identifier.");
      const now = new Date().toISOString();
      const rec: Stored = { id: `vault-${nextId++}`, name, category: inp.category, env_var_name: env, username_or_hint: opt(inp.username_or_hint), url_or_scope: opt(inp.url_or_scope), project_id: opt(inp.project_id), secret_value: secret, created_at: now, updated_at: now };
      items = [rec, ...items];
      return { status: 201, body: summary(rec) };
    }
    const rev = /^\/api\/vault\/items\/([^/]+)\/reveal$/.exec(pathname);
    if (method === "POST" && rev) {
      const found = items.find((i) => i.id === decodeURIComponent(rev[1]!));
      return found ? { status: 200, body: { id: found.id, secret_value: found.secret_value } satisfies VaultRevealResponse } : err(404, "not_found", "not found");
    }
    const item = /^\/api\/vault\/items\/([^/]+)$/.exec(pathname);
    if (item) {
      const id = decodeURIComponent(item[1]!), idx = items.findIndex((i) => i.id === id);
      if (idx === -1) return err(404, "not_found", `vault item ${id}`);
      if (method === "PATCH") {
        const inp = (body ?? {}) as VaultUpdateItemInput, cur = items[idx]!, nextName = inp.name !== undefined ? inp.name.trim() : cur.name, nextEnv = inp.env_var_name !== undefined ? opt(inp.env_var_name) : cur.env_var_name;
        if (!nextName) return err(400, "invalid", "name: enter a name for this item.");
        if (nextEnv && !ENV_RE.test(nextEnv)) return err(400, "invalid", "env_var_name: use an uppercase POSIX identifier.");
        items[idx] = { ...cur, name: nextName, category: inp.category ?? cur.category, env_var_name: nextEnv, username_or_hint: inp.username_or_hint !== undefined ? opt(inp.username_or_hint) : cur.username_or_hint, url_or_scope: inp.url_or_scope !== undefined ? opt(inp.url_or_scope) : cur.url_or_scope, project_id: inp.project_id !== undefined ? opt(inp.project_id) : cur.project_id, secret_value: inp.secret_value || cur.secret_value, updated_at: new Date().toISOString() };
        return { status: 200, body: summary(items[idx]!) };
      }
      if (method === "DELETE") { items = items.filter((i) => i.id !== id); return { status: 204 }; }
    }
    return err(404, "not_found", `No vault mock for ${method} ${pathname}.`);
  };
  return { reset, handle };
}
