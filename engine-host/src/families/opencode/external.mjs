import { withTimeout } from "../shared.mjs";
import { CONNECT_TIMEOUT_MS, INFO_TIMEOUT_MS, hostError, parseSemver, serverCapabilities } from "./server.mjs";

/** Builds a UTF-8 Basic Authorization header for an OpenCode server password. */
export function basicAuthHeader(password) {
  if (typeof password !== "string" || password.length === 0) return undefined;
  return `Basic ${Buffer.from(`opencode:${password}`, "utf8").toString("base64")}`;
}

function classifyVersion(version) {
  const parsed = parseSemver(version);
  if (!parsed) return undefined;
  return { generation: parsed.major >= 2 ? "v2" : "v1", version: version.trim() };
}

function classifyProbeResponse(path, { status, contentType, body }) {
  if (status === 401) return "unauthorized";
  const mediaType = contentType?.split(";")[0]?.trim().toLowerCase();
  if (status !== 200 || mediaType !== "application/json") return undefined;
  let parsed;
  try {
    parsed = JSON.parse(body);
  } catch {
    return undefined;
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return undefined;
  if (path === "/api/info") {
    if (typeof parsed.version !== "string" || !Number.isInteger(parsed.pid)) return undefined;
    const classified = classifyVersion(parsed.version);
    return classified ? { ...classified, pid: parsed.pid } : undefined;
  }
  if (parsed.healthy !== true || typeof parsed.version !== "string") return undefined;
  return classifyVersion(parsed.version);
}

/**
 * Probes an external OpenCode server at `serverUrl`.
 * Tries `GET <base>/api/info` (v2: `{ version, pid }`), falling back to
 * `GET <base>/global/health` (v1: `{ healthy: true, version }`).
 * Returns `{ generation, version, pid? }`, `"unauthorized"` on HTTP 401, or `undefined`
 * if neither endpoint identified itself as OpenCode.
 */
export async function probeExternalServer(serverUrl, serverPassword = "", { fetchImpl = globalThis.fetch, timeoutMs = INFO_TIMEOUT_MS } = {}) {
  const raw = typeof serverUrl === "string" ? serverUrl.trim() : "";
  let baseUrl;
  try {
    baseUrl = new URL(raw);
  } catch {
    throw hostError("InvalidServerUrl", "The OpenCode server URL is not a valid http:// or https:// URL.", "invalid_request");
  }
  if (baseUrl.protocol !== "http:" && baseUrl.protocol !== "https:") {
    throw hostError("InvalidServerUrl", "The OpenCode server URL is not a valid http:// or https:// URL.", "invalid_request");
  }
  const authorization = basicAuthHeader(serverPassword);
  const headers = authorization ? { Authorization: authorization } : undefined;

  for (const path of ["/api/info", "/global/health"]) {
    const target = new URL(baseUrl.href);
    target.pathname = `${target.pathname.replace(/\/+$/, "")}${path}`;
    const controller = new AbortController();
    let response;
    let body;
    try {
      const result = await withTimeout(
        (async () => {
          const res = await fetchImpl(target.href, { method: "GET", ...(headers ? { headers } : {}), signal: controller.signal });
          const text = await res.text();
          return { res, text };
        })(),
        timeoutMs,
        () => {
          controller.abort();
          return hostError("OpenCodeTimeout", "Timed out while checking the OpenCode server version.", "network");
        },
      );
      response = result.res;
      body = result.text;
    } catch (cause) {
      controller.abort();
      if (cause?.kind) throw cause;
      // Keep URLs/passwords out of surfaced error messages.
      throw hostError("OpenCodeUnreachable", "Couldn't reach the OpenCode server.", "network", cause);
    }
    const contentType = typeof response.headers?.get === "function" ? response.headers.get("content-type") : response.headers?.["content-type"];
    const classified = classifyProbeResponse(path, { status: response.status, contentType: contentType ?? undefined, body });
    if (classified === "unauthorized") return "unauthorized";
    if (classified !== undefined) return classified;
  }
  return undefined;
}

/** Connects the OpenCode SDK client, subscribes to SSE before work, and reads server version/capabilities. */
export async function connectServerStream(server, { sdk, baseUrl, password, generation, onEvent, lose }) {
  const { OpenCode } = await sdk();
  const auth = basicAuthHeader(password);
  server.client = OpenCode.make({ baseUrl, ...(auth ? { headers: { Authorization: auth } } : {}) });
  // Subscribe before any work: the stream is volatile, and server.connected proves it is live.
  let connected;
  const ready = new Promise((resolve) => (connected = resolve));
  const stream = server.client.event.subscribe({}, { signal: server.abort.signal });
  void (async () => {
    try {
      for await (const event of stream) {
        if (event?.type === "server.connected") connected();
        onEvent(server, event);
      }
      lose(server, new Error("The OpenCode event stream ended."));
    } catch (cause) {
      lose(server, cause);
    }
  })();
  await withTimeout(ready, CONNECT_TIMEOUT_MS, () => hostError("OpenCodeNotReady", "Timed out waiting for the OpenCode event stream.", "network"));
  let info;
  if (!(server.external && generation === "v1")) {
    info = await withTimeout(server.client.server.info(), INFO_TIMEOUT_MS, () => hostError("OpenCodeNotReady", "Timed out waiting for the OpenCode server.", "network"));
  }
  server.version = info?.version ?? server.version;
  server.generation = generation ?? server.generation;
  server.capabilities = serverCapabilities(server.version, server.generation);
}
