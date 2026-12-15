import type { JsonValue } from "../../../api/types";
import type { ProviderInstance } from "../../../generated/ProviderInstance";

const isStringArray = (value: unknown): value is string[] =>
  Array.isArray(value) && value.every((item) => typeof item === "string");

const isStringRecord = (value: unknown): value is Record<string, string> =>
  value !== null && typeof value === "object" && !Array.isArray(value)
    && Object.values(value).every((item) => typeof item === "string");

export type ProviderInstanceRecord = ProviderInstance & {
  config_dir?: string | null;
  base_url?: string | null;
};

export function readInstance(value: JsonValue): ProviderInstanceRecord | null {
  if (!value || typeof value !== "object" || Array.isArray(value) || typeof value.id !== "string" || typeof value.driver !== "string") return null;
  return {
    id: value.id,
    driver: value.driver,
    enabled: value.enabled !== false,
    ...(typeof value.name === "string" ? { name: value.name } : {}),
    ...(typeof value.accent === "string" ? { accent: value.accent } : {}),
    ...(typeof value.program === "string" ? { program: value.program } : {}),
    ...(typeof value.auto_compact_window === "string" ? { auto_compact_window: value.auto_compact_window } : {}),
    ...(typeof value.config_dir === "string" ? { config_dir: value.config_dir } : {}),
    ...(typeof value.base_url === "string" ? { base_url: value.base_url } : {}),
    ...(isStringArray(value.args) ? { args: value.args } : {}),
    ...(isStringRecord(value.environment) ? { environment: value.environment } : {}),
    ...(isStringArray(value.projects) ? { projects: value.projects } : {}),
    ...(typeof value.server_url === "string" ? { server_url: value.server_url } : {}),
    ...(typeof value.auth_method === "string" ? { auth_method: value.auth_method } : {}),
    ...(typeof value.gcp_project === "string" ? { gcp_project: value.gcp_project } : {}),
    ...(typeof value.gcp_location === "string" ? { gcp_location: value.gcp_location } : {}),
    ...(isStringArray(value.launch_args) ? { launch_args: value.launch_args } : {}),
  };
}
/** Touch one existing record's fields, preserving peer and forward fields verbatim. */
export function patchInstance(all: JsonValue[], id: string, fields: Record<string, JsonValue | undefined>): JsonValue[] {
  if (all.filter((value) => readInstance(value)?.id === id).length !== 1) throw new Error("Provider instance changed. Reload before saving.");
  return all.map((value) => {
    if (readInstance(value)?.id !== id || !value || typeof value !== "object" || Array.isArray(value)) return value;
    const next = { ...value };
    for (const [key, field] of Object.entries(fields)) { if (field === undefined) delete next[key]; else next[key] = field; }
    return next;
  });
}
export function newInstanceId(driver: string, label: string, ids: ReadonlySet<string>): string {
  const slug = label.trim().toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_+|_+$/g, "").slice(0, 48);
  const base = `${driver}_${slug || "work"}`.slice(0, 64);
  let result = base;
  for (let suffix = 2; ids.has(result); suffix += 1) result = `${base.slice(0, 58)}_${suffix}`;
  return result;
}
export const validInstanceId = (id: string) => /^[A-Za-z][A-Za-z0-9_-]{0,63}$/.test(id);
export const accentColor = (value: string) => /^#[\da-f]{6}$/i.test(value) ? value.toLowerCase() : null;
/** Six digits from 100000, or exactly 1000000; empty uses Claude's default. */
export const validCompactWindow = (value: string) => value === "" || value === "1000000" || /^[1-9]\d{5}$/.test(value);
const LOOPBACK_HOSTS = new Set(["localhost", "127.0.0.1", "[::1]", "::1"]);
const hasControlOrWhitespace = (value: string) =>
  /\s/.test(value) || [...value].some((ch) => { const code = ch.charCodeAt(0); return code <= 0x1f || code === 0x7f; });
/** Empty uses Anthropic directly; otherwise requires https:// or loopback http:// with no userinfo. */
export function validBaseUrl(value: string): boolean {
  if (value === "") return true;
  if (value.length > 2048 || hasControlOrWhitespace(value)) return false;
  if (!/^https?:\/\//i.test(value)) return false;
  try {
    const parsed = new URL(value);
    if (parsed.username !== "" || parsed.password !== "") return false;
    if (parsed.protocol === "https:") return parsed.hostname.length > 0;
    if (parsed.protocol === "http:") return LOOPBACK_HOSTS.has(parsed.hostname.toLowerCase());
    return false;
  } catch {
    return false;
  }
}
/** The six colours the instance editor offers. */
export const INSTANCE_COLORS = ["#ef4444", "#f59e0b", "#16a34a", "#3b82f6", "#a855f7", "#64748b"] as const;
/** Arguments as one line: an argument with spaces or quotes is written in double quotes. */
export const formatArgs = (args: readonly string[]) => args.map((arg) => (arg === "" || /[\s"]/.test(arg) ? JSON.stringify(arg) : arg)).join(" ");
/** The reverse of formatArgs: whitespace separates arguments, double quotes keep one together. */
export function parseArgs(text: string): string[] {
  const out: string[] = [];
  for (const match of text.matchAll(/"((?:[^"\\]|\\.)*)"|(\S+)/g)) {
    if (match[2] !== undefined) { out.push(match[2]); continue; }
    try { out.push(JSON.parse(`"${match[1]}"`) as string); } catch { out.push(match[1] ?? ""); }
  }
  return out;
}

const SECRET_ENV_KEY_RE = /(?:^|_)(?:API_KEY|TOKEN|SECRET|PASSWORD|PASSWD|PRIVATE_KEY|ACCESS_KEY|AUTH_KEY|CREDENTIAL)(?:$|_)/i;
/** True for key names that look like credentials and belong in OS keychain secrets, not plain config. */
export const isSecretLikeEnvKey = (key: string) => SECRET_ENV_KEY_RE.test(key.trim());
/** Valid POSIX-style environment variable name. */
export const validEnvKey = (key: string) => /^[A-Z_][A-Z0-9_]{0,127}$/.test(key.trim());

/** Optional http:// or https:// server URL without embedded userinfo. */
export function validServerUrl(url: string): boolean {
  const trimmed = url.trim();
  if (trimmed === "") return true;
  if (trimmed.length > 512 || /\s/.test(trimmed)) return false;
  const split = trimmed.indexOf("://");
  if (split < 0) return false;
  const rest = trimmed.slice(split + 3);
  const authority = rest.split(/[/?#]/, 1)[0] ?? "";
  if (authority.includes("@")) return false;
  try {
    const parsed = new URL(trimmed);
    return (parsed.protocol === "http:" || parsed.protocol === "https:") && parsed.hostname !== "" && parsed.username === "" && parsed.password === "";
  } catch {
    return false;
  }
}

export const validAuthMethod = (method: string) => method.trim() === "" || /^[a-z0-9_-]{1,32}$/.test(method.trim());
export const validGcpProject = (project: string) => project.trim() === "" || /^[A-Za-z0-9_.:-]{1,128}$/.test(project.trim());
export const validGcpLocation = (location: string) => location.trim() === "" || /^[A-Za-z0-9_-]{1,64}$/.test(location.trim());

export const ANTIGRAVITY_AUTH_METHODS = [
  { value: "", label: "Default" },
  { value: "oauth", label: "OAuth" },
  { value: "enterprise", label: "Enterprise" },
  { value: "api_key", label: "API key" },
  { value: "vertex", label: "Vertex AI" },
  { value: "browser", label: "Browser" },
  { value: "device_code", label: "Device code" },
] as const;
