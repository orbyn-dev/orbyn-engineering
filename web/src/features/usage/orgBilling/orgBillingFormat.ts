import type { OrgBillingConnection, OrgBillingProviderSupport, OrgCurrencyAmount } from "../api";
import type { OrgBillingIssue } from "./useOrgBilling";
import { toFailure } from "../../../lib/useAsync";
import { formatCost, formatReadWindow } from "../usageReadings";

const ORG_PROVIDER_LABELS: Record<string, string> = {
  openai: "OpenAI",
  anthropic: "Anthropic",
  deepseek: "DeepSeek",
  opencode: "OpenCode",
  antigravity: "Antigravity",
  pi: "Pi",
  cursor: "Cursor",
  personal: "Personal",
};

export const orgProviderLabel = (provider: string): string =>
  ORG_PROVIDER_LABELS[provider] ?? (provider ? provider.charAt(0).toUpperCase() + provider.slice(1) : provider);

/** Organization statement amounts always carry their explicit currency code, and never invent a zero. */
export function orgMoney(costs: readonly OrgCurrencyAmount[]): string {
  if (costs.length === 0) return "—";
  return costs.map((entry) => `${formatCost(entry.amount, entry.currency)} ${entry.currency.trim().toUpperCase()}`).join(" · ");
}

export function formatUtcDate(iso: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  return at.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
}

export function formatUtcTime(iso: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  return `${String(at.getUTCHours()).padStart(2, "0")}:${String(at.getUTCMinutes()).padStart(2, "0")} UTC`;
}

/** The inclusive UTC-day window shown for an exclusive `[since, until)` report window. */
export function formatUtcDayWindow(since: string, until: string): string {
  const end = new Date(until);
  if (Number.isNaN(end.getTime())) return `${formatUtcDate(since)} – ${until}`;
  end.setUTCDate(end.getUTCDate() - 1);
  return formatReadWindow(since, end.toISOString());
}

export function orgAttentionMessage(connection: Pick<OrgBillingConnection, "status" | "message">): string {
  switch (connection.status) {
    case "keychain_unavailable":
      return "There is no usable keychain on this computer. Reconnect to save a new Admin API key.";
    case "keychain_blocked":
      return "The system keychain refused access for now. Unlock it or allow Orbyn access, then retry.";
    case "keychain_access_denied":
      return "macOS refused this build access to the saved Admin API key. Reconnect to re-enter and save the key, or allow Orbyn in Keychain Access and retry.";
    case "keychain_failed":
      return "The system keychain failed to read the saved Admin API key. Reconnect to save a new one.";
    case "missing_key":
      return "The saved Admin API key is missing. Reconnect to save a new one.";
    case "binding_mismatch":
    case "key_binding_mismatch":
      return "The stored Admin API key does not match this connection’s metadata or base URL. Reconnect to rebind it.";
    case "corrupt_metadata":
      return "Stored organization billing metadata is corrupt; reconnect or disconnect to reset.";
    default:
      return connection.message ?? "This organization billing connection needs attention. Reconnect or disconnect to reset.";
  }
}

function encodeBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]!);
  return btoa(binary);
}

function secretForms(secret: string): string[] {
  const out = new Set<string>([secret, encodeURIComponent(secret), JSON.stringify(secret).slice(1, -1)]);
  const addB64 = (b64: string) => { out.add(b64); out.add(b64.replace(/=+$/, "")); };
  try { addB64(btoa(secret)); } catch { /* non-Latin-1 */ }
  try { addB64(encodeBase64(new TextEncoder().encode(secret))); } catch { /* unavailable */ }
  return [...out].filter((form) => form !== "").sort((a, b) => b.length - a.length);
}

function scrubBillingSecret(text: string, secret?: string): string {
  if (!secret) return text;
  let clean = text;
  for (const form of secretForms(secret)) clean = clean.split(form).join("[removed]");
  return clean;
}

export function connectErrorMessage(caught: unknown, provider: string, providers: readonly OrgBillingProviderSupport[], submittedKey?: string): string {
  const failure = toFailure(caught);
  switch (failure.code) {
    case "invalid_key":
      return "Enter a separate Admin API key without spaces or line breaks.";
    case "invalid_input": {
      const text = scrubBillingSecret(failure.message, submittedKey);
      if (/base url/i.test(text)) {
        return "Base URL must be https://, or http:// only for localhost or loopback hosts. No embedded credentials, query or fragment.";
      }
      if (/org_id|header/i.test(text)) return "Organization ID contains invalid header characters. Use a plain value without line breaks.";
      return text || "Check the organization billing details and try again.";
    }
    case "unsupported_provider":
      return providers.find((entry) => entry.provider === provider)?.reason ?? scrubBillingSecret(failure.message, submittedKey);
    case "keychain_unavailable":
      return "There is no usable keychain on this computer. Nothing was saved.";
    case "keychain_blocked":
      return "The system keychain refused access for now. Unlock it or allow Orbyn access, then try again. Nothing was saved.";
    case "keychain_access_denied":
      return "macOS refused this build access to the saved Admin API key. Re-enter and save the key, or allow Orbyn in Keychain Access, then try again. Nothing was saved.";
    case "keychain_failed":
      return "The system keychain failed to write the Admin API key. Nothing was saved.";
    case "store_error":
      return "Organization billing metadata could not be saved. The new keychain entry was rolled back; the previous connection is intact.";
    default: {
      const raw = failure.code === "unexpected" && caught instanceof Error
        ? caught.message
        : failure.message || "Organization billing could not be saved.";
      return scrubBillingSecret(raw, submittedKey) || "Organization billing could not be saved.";
    }
  }
}

export interface IssueView {
  message: string;
  action: "update" | "retry" | null;
}

export function reconcileIssueView(issue: OrgBillingIssue, provider: string, providers: readonly OrgBillingProviderSupport[]): IssueView {
  switch (issue.code) {
    case "org_billing_auth_failed":
      return { message: "The provider rejected this Admin API key.", action: "update" };
    case "org_billing_forbidden":
      return { message: "This Admin API key does not have organization usage and cost read permissions.", action: "update" };
    case "org_billing_rate_limited":
      return { message: "The provider asked Orbyn to slow down. Try again in a minute.", action: "retry" };
    case "org_billing_upstream_error":
      return { message: "The provider did not answer. Check the base URL and try again.", action: "retry" };
    case "invalid_input": {
      const text = issue.message;
      if (/base url/i.test(text)) return { message: "The base URL is invalid. Update the Admin API key with a valid base URL and try again.", action: "update" };
      if (/window|since|until/i.test(text)) return { message: "The reconciliation window is invalid. Try again with a valid UTC window.", action: "retry" };
      return { message: text || "The reconciliation window or base URL is invalid.", action: "retry" };
    }
    case "store_error":
      return { message: "Organization billing metadata could not be saved. Try again.", action: "retry" };
    case "unsupported_provider":
      return { message: providers.find((entry) => entry.provider === provider)?.reason ?? "Organization billing is not supported for this provider.", action: null };
    default:
      return { message: issue.message || "Organization reconciliation failed. Try again.", action: "retry" };
  }
}
