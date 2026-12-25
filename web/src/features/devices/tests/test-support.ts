import { act } from "@testing-library/react";
import { vi } from "vitest";
import { setDevicesApi } from "../api";
import type { ActionResult, ActionType, Device, DeviceAction, DeviceDetail, DeviceList, DevicesApi } from "../contract";

export const PIXEL_DEVICE: Device = {
  id: "android:Pixel_8_API_35",
  name: "Pixel 8",
  platform: "android",
  state: "booted",
  version: "15",
  foldable: false,
  orientation: "portrait",
};

export function installDeviceApi(options: {
  device?: Device;
  actions?: ActionType[];
  image?: string;
  checkId?: boolean;
  detail?: () => Promise<DeviceDetail>;
  act?: (action: DeviceAction, call: number) => Promise<ActionResult>;
} = {}) {
  const device = options.device ?? PIXEL_DEVICE;
  const calls: DeviceAction[] = [];
  const timedCalls: { at: number; action: DeviceAction }[] = [];
  const answered: number[] = [];
  const defaultAnswer = (): ActionResult =>
    options.image !== undefined ? { ok: true, device, image: options.image } : { ok: true, device };
  const api: DevicesApi = {
    list: async (): Promise<DeviceList> => ({ devices: [device], platforms: [] }),
    detail: async (): Promise<DeviceDetail> =>
      options.detail
        ? options.detail()
        : { ...device, actions: options.actions ?? ["screenshot", "frame", "power_off"] },
    act: async (id, action) => {
      if (options.checkId && id !== device.id) throw new Error("wrong device");
      calls.push(action);
      timedCalls.push({ at: Date.now(), action });
      const result = await (options.act ? options.act(action, calls.length) : Promise.resolve(defaultAnswer()));
      answered.push(Date.now());
      return result;
    },
    tools: async () => ({ tools: [], checked_at: "2026-11-08T10:00:00Z" }),
    installAgentDevice: async () => ({ state: "done" as const }),
    start: async () => { throw new Error("not used"); },
    restart: async () => { throw new Error("not used"); },
  };
  setDevicesApi(api);
  return { api, calls, timedCalls, answered };
}

export const flushLiveTimers = async (ms = 0) => {
  // The stream chains several awaits (detail, visibility, act); a few zero-timer turns flush them all inside act.
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
    for (let turn = 0; turn < 3; turn += 1) await vi.advanceTimersByTimeAsync(0);
    await Promise.resolve();
  });
};
