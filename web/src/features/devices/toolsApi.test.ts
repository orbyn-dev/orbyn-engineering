import { afterEach, expect, it, vi } from "vitest";
import { sendsPersonKey } from "../../api/personKey";
import { deviceToolsApi, setDeviceToolsApi, toolsRouteMissing } from "./toolsApi";

afterEach(() => { setDeviceToolsApi(null); vi.unstubAllGlobals(); });

const answer = (status: number, body: unknown) => vi.fn(async (_url: string, _init?: RequestInit) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } }));

it("reads the tools with the encoded device id and no body", async () => {
  const fetching = answer(200, { controls: [] });
  vi.stubGlobal("fetch", fetching);
  await deviceToolsApi().read("android:Pixel Fold/1");
  const [url, init] = fetching.mock.calls[0]!;
  expect(String(url)).toContain("/api/devices/android%3APixel%20Fold%2F1/tools");
  expect(init?.method).toBe("GET");
  expect(init?.body).toBeUndefined();
});

it("puts one typed change and returns the state read back", async () => {
  const fetching = answer(200, { controls: ["appearance"] });
  vi.stubGlobal("fetch", fetching);
  const state = await deviceToolsApi().change("ios:7C2D-0001", { type: "appearance", mode: "dark" });
  expect(state.controls).toEqual(["appearance"]);
  const [url, init] = fetching.mock.calls[0]!;
  expect(String(url)).toContain("/api/devices/ios%3A7C2D-0001/tools");
  expect(init?.method).toBe("PUT");
  expect(JSON.parse(String(init?.body))).toEqual({ type: "appearance", mode: "dark" });
});

it("posts the push body to the push route", async () => {
  const fetching = answer(200, { ok: false, reason: "not shown" });
  vi.stubGlobal("fetch", fetching);
  const outcome = await deviceToolsApi().push("ios:7C2D-0001", { app: "com.acme.orders", payload: '{"aps":{}}' });
  expect(outcome.ok).toBe(false);
  const [url, init] = fetching.mock.calls[0]!;
  expect(String(url)).toContain("/api/devices/ios%3A7C2D-0001/push");
  expect(init?.method).toBe("POST");
  expect(JSON.parse(String(init?.body))).toEqual({ app: "com.acme.orders", payload: '{"aps":{}}' });
});

it("lets a 404 through, because it is the older-service signal the drawer falls back on", async () => {
  vi.stubGlobal("fetch", answer(404, { code: "not_found", message: "No such route." }));
  const failure = await deviceToolsApi().read("ios:7C2D-0001").catch((error: unknown) => error);
  expect(toolsRouteMissing(failure)).toBe(true);
  expect(failure).toMatchObject({ status: 404 });
  const other = await deviceToolsApi().read("ios:7C2D-0001").catch((error: unknown) => error);
  expect(toolsRouteMissing(other)).toBe(true);
});

it("does not mistake another failure for the missing route", async () => {
  const failure = await deviceToolsApi().read("ios:7C2D-0001").catch((error: unknown) => error);
  expect(failure).toBeInstanceOf(Error);
  expect(toolsRouteMissing(failure)).toBe(false);
});

it("sends the person key on the two writes and never on the read", () => {
  expect(sendsPersonKey("GET", "/api/devices/ios%3A7C2D-0001/tools")).toBe(false);
  expect(sendsPersonKey("PUT", "/api/devices/ios%3A7C2D-0001/tools")).toBe(true);
  expect(sendsPersonKey("POST", "/api/devices/ios%3A7C2D-0001/push")).toBe(true);
});
