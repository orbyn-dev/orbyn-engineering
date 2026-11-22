import { afterEach, expect, it, vi } from "vitest";
import { readWindowChrome, windowChromeAction } from "./windowChrome";

const win = window as unknown as { __TAURI_INTERNALS__?: { invoke: ReturnType<typeof vi.fn> } };
afterEach(() => { delete win.__TAURI_INTERNALS__; });
it("is absent in a browser and never calls native commands", async () => {
  expect(await readWindowChrome()).toBeNull();
  await expect(windowChromeAction({ action: "close" })).rejects.toThrow("unavailable");
});
it("accepts only an actual supported native state", async () => {
  const invoke = vi.fn(async () => ({ supported: true, enabled: false, maximized: false, fullscreen: false, generation: "1" }));
  win.__TAURI_INTERNALS__ = { invoke };
  expect(await readWindowChrome()).toEqual({ supported: true, enabled: false, maximized: false, fullscreen: false, generation: "1" });
  expect(invoke).toHaveBeenCalledWith("window_chrome", { request: { action: "status" } });
  invoke.mockResolvedValueOnce({ supported: true, enabled: false, maximized: "false", fullscreen: false, generation: "1" } as never);
  await expect(readWindowChrome()).rejects.toThrow("invalid_state");
});
it("does not retry a native effect or turn failure into success", async () => {
  const invoke = vi.fn(async () => { throw new Error("forbidden"); });
  win.__TAURI_INTERNALS__ = { invoke };
  await expect(windowChromeAction({ action: "close" })).rejects.toThrow("forbidden");
  expect(invoke).toHaveBeenCalledTimes(1);
});
it("rejects nonfinite popup positions before invoking native code", async () => {
  const invoke = vi.fn(); win.__TAURI_INTERNALS__ = { invoke };
  await expect(windowChromeAction({ action: "app_menu", x: NaN, y: 44 })).rejects.toThrow("invalid_anchor");
  expect(invoke).not.toHaveBeenCalled();
});
