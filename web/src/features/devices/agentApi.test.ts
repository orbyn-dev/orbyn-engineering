import { afterEach, expect, it, vi } from "vitest";
import { sendsPersonKey } from "../../api/personKey";
import { agentApi, agentRouteMissing, setAgentApi } from "./agentApi";

afterEach(() => { setAgentApi(null); vi.unstubAllGlobals(); });

const answer = (status: number, body: unknown) => vi.fn(async (_url: string, _init?: RequestInit) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } }));

const state = (enabled: boolean) => ({ enabled, request: null, grant: null });

it("reads the access state with no body", async () => {
  const fetching = answer(200, state(false));
  vi.stubGlobal("fetch", fetching);
  const read = await agentApi().read();
  expect(read.enabled).toBe(false);
  const [url, init] = fetching.mock.calls[0]!;
  expect(String(url)).toBe("/api/devices/agent-access");
  expect(init?.method).toBe("GET");
  expect(init?.body).toBeUndefined();
});

it("puts one typed switch setting and returns the state read back", async () => {
  const fetching = answer(200, state(true));
  vi.stubGlobal("fetch", fetching);
  const read = await agentApi().setAccess(true);
  expect(read.enabled).toBe(true);
  const [url, init] = fetching.mock.calls[0]!;
  expect(String(url)).toBe("/api/devices/agent-access");
  expect(init?.method).toBe("PUT");
  expect(JSON.parse(String(init?.body))).toEqual({ enabled: true });
});

it("posts one answer with the encoded request id and the person's words", async () => {
  const fetching = answer(200, state(true));
  vi.stubGlobal("fetch", fetching);
  await agentApi().answer("req/1", "deny", "Use the emulator, not my phone.");
  const [url, init] = fetching.mock.calls[0]!;
  expect(String(url)).toBe("/api/devices/agent-access/requests/req%2F1/answer");
  expect(init?.method).toBe("POST");
  expect(JSON.parse(String(init?.body))).toEqual({ decision: "deny", reply: "Use the emulator, not my phone." });
});

it("omits the reply when there is none", async () => {
  const fetching = answer(200, state(true));
  vi.stubGlobal("fetch", fetching);
  await agentApi().answer("req-1", "thread");
  const [, init] = fetching.mock.calls[0]!;
  expect(JSON.parse(String(init?.body))).toEqual({ decision: "thread" });
});

it("deletes only the grant the filter names", async () => {
  const fetching = answer(200, state(true));
  vi.stubGlobal("fetch", fetching);
  await agentApi().revoke({ thread: "preview-thread", device: "ios:7C2D-0001" });
  const [url, init] = fetching.mock.calls[0]!;
  expect(String(url)).toContain("/api/devices/agent-access/grant");
  expect(String(url)).toContain("thread=preview-thread");
  expect(String(url)).toContain("device=ios%3A7C2D-0001");
  expect(init?.method).toBe("DELETE");
});

it("lets a 404 through, because it is the older-service signal the panel falls back on", async () => {
  vi.stubGlobal("fetch", answer(404, { code: "not_found", message: "No such route." }));
  const failure = await agentApi().read().catch((error: unknown) => error);
  expect(agentRouteMissing(failure)).toBe(true);
  expect(failure).toMatchObject({ status: 404 });
});

it("does not mistake another failure for the missing route", async () => {
  vi.stubGlobal("fetch", answer(502, { code: "tool_failed", message: "The device tool could not do that. Try again." }));
  const failure = await agentApi().read().catch((error: unknown) => error);
  expect(failure).toBeInstanceOf(Error);
  expect(agentRouteMissing(failure)).toBe(false);
});

it("sends the person key on the three writes and never on the read", () => {
  expect(sendsPersonKey("GET", "/api/devices/agent-access")).toBe(false);
  expect(sendsPersonKey("PUT", "/api/devices/agent-access")).toBe(true);
  expect(sendsPersonKey("POST", "/api/devices/agent-access/requests/req-1/answer")).toBe(true);
  expect(sendsPersonKey("DELETE", "/api/devices/agent-access/grant")).toBe(true);
  // The two shim routes open with the per-run agent token, never the person key.
  expect(sendsPersonKey("POST", "/api/devices/agent-access/requests")).toBe(false);
  expect(sendsPersonKey("GET", "/api/devices/agent-access/requests/req-1")).toBe(false);
});
