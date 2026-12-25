import type { MockContext } from "../api/state.ts";
import { err, type MockResponse } from "../api/types.ts";
import { orgBillingProviders, orgBillingReport } from "../fixtures/usageScenarios.ts";

const support = (provider: string) => orgBillingProviders().find((entry) => entry.provider === provider && entry.supported);

const hasControlChar = (value: string): boolean =>
  [...value].some((char) => {
    const code = char.codePointAt(0) ?? 0;
    return code < 0x20 || code === 0x7f;
  });

const unsupported = (provider: string) =>
  err(400, "unsupported_provider", `organization billing reconciliation is not supported for provider \`${provider}\``);

/** Dev-mock handlers for the optional organization billing routes. */
export function handleOrgBillingRoute(
  ctx: MockContext,
  key: string,
  seg: string[],
  data: Record<string, unknown>,
): MockResponse | null {
  if (seg[0] !== "api" || seg[1] !== "usage" || seg[2] !== "billing" || seg[3] !== "org") return null;
  const method = key.slice(0, key.indexOf(" "));
  if (method === "GET" && seg.length === 4) {
    return { status: 200, body: { connections: structuredClone(ctx.orgBillingConnections), providers: orgBillingProviders() } };
  }
  if (method === "GET" && seg.length === 6 && seg[5] === "reconcile") {
    const provider = seg[4]!;
    if (!support(provider)) return unsupported(provider);
    const connection = ctx.orgBillingConnections.find((entry) => entry.provider === provider);
    if (!connection || connection.status !== "connected") {
      return err(404, "not_connected", `organization billing is not connected for provider \`${provider}\``);
    }
    return { status: 200, body: orgBillingReport(provider, connection.org_id) };
  }
  if (method === "PUT" && seg.length === 5) {
    const provider = seg[4]!;
    if (!support(provider)) return unsupported(provider);
    const apiKey = typeof data.admin_api_key === "string" ? data.admin_api_key : "";
    if (!apiKey || apiKey.length > 512 || /\s/.test(apiKey) || hasControlChar(apiKey)) {
      return err(400, "invalid_key", "the admin API key is empty, too long, or contains whitespace or control characters");
    }
    const orgId = typeof data.org_id === "string" ? data.org_id.trim() : "";
    if (orgId && (orgId.length > 256 || hasControlChar(orgId))) {
      return err(400, "invalid_input", "invalid organization billing input: org_id contains invalid header or control characters");
    }
    const rawBase = typeof data.base_url === "string" ? data.base_url.trim() : "";
    if (rawBase) {
      let url: URL;
      try { url = new URL(rawBase); } catch { return err(400, "invalid_input", "invalid organization billing base URL: must be a valid http or https URL"); }
      const loopback = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
      if (url.protocol !== "https:" && !(url.protocol === "http:" && loopback)) {
        return err(400, "invalid_input", "invalid organization billing base URL: plain http:// is only allowed for loopback hosts");
      }
      if (url.username || url.password || url.search || url.hash) {
        return err(400, "invalid_input", "invalid organization billing base URL: URL must not contain credentials, query or fragment");
      }
    }
    const previous = ctx.orgBillingConnections.find((entry) => entry.provider === provider);
    const label = typeof data.label === "string" ? data.label.trim() : "";
    const next = {
      provider, status: "connected", connected_at: ctx.now(),
      ...(orgId ? { org_id: orgId } : {}), ...(label ? { label } : {}), ...(rawBase ? { base_url: rawBase.replace(/\/+$/, "") } : {}),
      ...(previous?.last_synced_at ? { last_synced_at: previous.last_synced_at } : {}),
    };
    ctx.orgBillingConnections = ctx.orgBillingConnections.some((entry) => entry.provider === provider)
      ? ctx.orgBillingConnections.map((entry) => (entry.provider === provider ? next : entry))
      : [...ctx.orgBillingConnections, next];
    return { status: 200, body: structuredClone(next) };
  }
  if (method === "DELETE" && seg.length === 5) {
    const provider = seg[4]!;
    if (!support(provider)) return unsupported(provider);
    ctx.orgBillingConnections = ctx.orgBillingConnections.map((entry) => (entry.provider === provider ? { provider, status: "disconnected" } : entry));
    return { status: 200, body: { provider, disconnected: true } };
  }
  return err(404, "not_found", `No mock for ${key} /${seg.join("/")}.`);
}
