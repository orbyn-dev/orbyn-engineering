/**
 * MOCK of the H26 Device tools routes, for jsdom tests and `#/preview/devices`. It is installed through
 * `setDeviceToolsApi` from `src/features/devices/toolsApi.ts`, the same way `createDevicesMock` stands in for the real
 * device client. It answers the generated contract (`DeviceToolsState`, `DeviceToolChange`, `PushOutcome`), refuses with
 * the service's own sentences, and records every write so a test can prove one press made one change.
 */
import { ApiFailure } from "../src/api/client.ts";
import type { DeviceElements } from "../src/generated/DeviceElements.ts";
import type { DeviceToolChange } from "../src/generated/DeviceToolChange.ts";
import type { DeviceToolsState } from "../src/generated/DeviceToolsState.ts";
import type { PushOutcome } from "../src/generated/PushOutcome.ts";
import type { PushRequest } from "../src/generated/PushRequest.ts";
import type { ToolControl } from "../src/generated/ToolControl.ts";
import { textStepName } from "../src/features/devices/tools/textSteps.ts";
import type { DeviceToolsApi } from "../src/features/devices/toolsApi.ts";

type Platform = "android" | "ios";

const IOS_CONTROLS: ToolControl[] = ["appearance", "increase_contrast", "text_size", "location", "permissions", "push"];
const ANDROID_CONTROLS: ToolControl[] = ["appearance", "increase_contrast", "reduce_motion", "text_size", "location", "permissions"];
const PLACES = ["Cupertino", "San Francisco", "London", "Tokyo", "Sydney"];
const IOS_PERMISSIONS = [
  { id: "photos", name: "Photos" },
  { id: "contacts", name: "Contacts" },
  { id: "calendar", name: "Calendar" },
];
const ANDROID_PERMISSIONS = [
  { id: "camera", name: "Camera" },
  { id: "notifications", name: "Notifications" },
  { id: "location", name: "Location" },
];

/** What `GET /api/devices/{id}/tools` answers before a mock test changes it: permission rows read Unknown. */
export function deviceToolsFixture(platform: Platform = "ios"): DeviceToolsState {
  const ios = platform === "ios";
  const fixed = ios ? IOS_PERMISSIONS : ANDROID_PERMISSIONS;
  return {
    controls: [...(ios ? IOS_CONTROLS : ANDROID_CONTROLS)],
    appearance: { mode: "light", increase_contrast: false, reduce_motion: ios ? null : false },
    text: { step: 4, name: "Large", bold: null },
    location: ios
      ? { place: "London", latitude: null, longitude: null, places: [...PLACES] }
      : { place: null, latitude: null, longitude: null, places: [...PLACES] },
    permissions: fixed.map((one) => ({ ...one, app: "com.acme.orders", asked_once: null, decision: null })),
    push: { apps: ios ? ["com.acme.orders", "com.orbyn.preview"] : [] },
  };
}

const STATUS: Record<string, [number, string]> = {
  not_found: [404, "No such route."],
  invalid_action: [400, "That action is not valid."],
  device_not_found: [404, "That device is no longer there."],
  device_busy: [409, "Another action is running on this device."],
  device_not_booted: [409, "Start the device first."],
  action_unsupported: [422, "This device cannot do that."],
  tool_failed: [502, "The device tool could not do that. Try again."],
  tool_timeout: [504, "The device did not answer in time."],
  tool_missing: [409, "Android tools were not found. Install Android platform-tools and the emulator."],
  tool_output_too_large: [413, "The device sent more than Orbyn can read."],
};

const refuse = (code: string): never => {
  const [status, message] = STATUS[code] ?? [502, "The service could not do that."];
  throw new ApiFailure(code, message, status);
};

const clone = (state: DeviceToolsState): DeviceToolsState => structuredClone(state);

const apply = (state: DeviceToolsState, change: DeviceToolChange): DeviceToolsState => {
  const next = clone(state);
  switch (change.type) {
    case "appearance": next.appearance.mode = change.mode; break;
    case "increase_contrast": next.appearance.increase_contrast = change.on; break;
    case "reduce_motion": next.appearance.reduce_motion = change.on; break;
    case "text_size": {
      const step = Math.min(12, Math.max(1, Math.round(change.step)));
      next.text = { step, name: textStepName(step) ?? next.text.name, bold: next.text.bold };
      break;
    }
    case "bold": next.text.bold = change.on; break;
    case "location":
      next.location.place = change.place;
      next.location.latitude = change.place === null ? change.latitude ?? null : null;
      next.location.longitude = change.place === null ? change.longitude ?? null : null;
      break;
    case "permission":
      next.permissions = next.permissions.map((one) =>
        one.id === change.id && one.app === change.app ? { ...one, decision: change.decision } : one);
      break;
  }
  return next;
};

/** The login screen of the frames: six labelled elements, one of them a password field the service has hidden. */
export function deviceElementsFixture(): DeviceElements {
  const one = (label: string, role: string, left: number, top: number, width: number, height: number) =>
    ({ label, role, bounds: { left, top, right: left + width, bottom: top + height } });
  return {
    elements: [
      one("Sign in", "Button", 48, 520, 192, 32),
      one("Email", "EditText", 48, 300, 192, 40),
      one("[hidden: password field]", "EditText", 48, 352, 192, 40),
      one("Forgot password?", "TextView", 48, 404, 120, 20),
      one("Back", "ImageButton", 8, 56, 40, 40),
      one("Create account", "Button", 48, 568, 192, 32),
    ],
    truncated: false,
  };
}

export interface DeviceToolsApiMock extends DeviceToolsApi {
  /** How many reads answered or failed. */
  readonly reads: number;
  /** Every change the drawer sent, in order (a refused write included). */
  readonly writes: DeviceToolChange[];
  /** Every push request the drawer sent, in order (a refused push included). */
  readonly pushes: PushRequest[];
  /** Every id the drawer asked `elements` for, in order (a failed read included). */
  readonly elementReads: string[];
  /** What the next reads answer; the default is the login screen. */
  setElements(elements: DeviceElements): void;
  /** Make the next elements read fail with this code. */
  failNextElements(code: string | null): void;
  /** Holds the next elements read until the returned function runs. */
  holdNextElements(): () => void;
  /** The current state, copied. */
  readState(): DeviceToolsState;
  setState(state: DeviceToolsState): void;
  /** Make the next read fail with this code (`not_found` is the older-service 404). */
  failNextRead(code: string | null): void;
  /** Make the next change fail with this code. */
  failNextWrite(code: string | null): void;
  /** Make the next push fail with this code. */
  failNextPush(code: string | null): void;
  /** Make the next push answer this outcome; `null` is the normal `{ok: true}`. */
  nextPush(outcome: PushOutcome | null): void;
  /** Holds the next change until the returned function runs, so a test can press again during one write. */
  holdNextWrite(): () => void;
}

/** The short name for callers that read this mock beside the `toolsApi` client. */
export const createToolsMock = createDeviceToolsApiMock;

export function createDeviceToolsApiMock(init: {
  platform?: Platform;
  state?: Partial<DeviceToolsState>;
  delayMs?: number;
} = {}): DeviceToolsApiMock {
  let state: DeviceToolsState = { ...deviceToolsFixture(init.platform ?? "ios"), ...init.state };
  let readFail: string | null = null;
  let writeFail: string | null = null;
  let pushFail: string | null = null;
  let pushAnswer: PushOutcome | null = null;
  let gate: Promise<void> | null = null;
  let release: (() => void) | null = null;
  let reads = 0;
  let elements: DeviceElements = deviceElementsFixture();
  let elementsFail: string | null = null;
  let elementsGate: Promise<void> | null = null;
  const elementReads: string[] = [];
  const writes: DeviceToolChange[] = [];
  const pushes: PushRequest[] = [];
  const wait = () => new Promise<void>((resolve) => setTimeout(resolve, init.delayMs ?? 0));
  const take = (held: string | null): string | null => held;
  return {
    get reads() { return reads; },
    writes,
    pushes,
    elementReads,
    setElements(next) { elements = structuredClone(next); },
    failNextElements(code) { elementsFail = code; },
    holdNextElements() {
      // The release is bound to this hold: it cannot release or clear a later one, and the read that starts next takes the gate.
      let release!: () => void;
      elementsGate = new Promise<void>((resolve) => { release = resolve; });
      return () => release();
    },
    readState: () => clone(state),
    setState(next) { state = clone(next); },
    failNextRead(code) { readFail = code; },
    failNextWrite(code) { writeFail = code; },
    failNextPush(code) { pushFail = code; },
    nextPush(outcome) { pushAnswer = outcome; },
    holdNextWrite() {
      gate = new Promise<void>((resolve) => { release = resolve; });
      return () => {
        const go = release;
        gate = null;
        release = null;
        go?.();
      };
    },
    async read() {
      reads += 1;
      await wait();
      const code = take(readFail);
      readFail = null;
      if (code !== null) refuse(code);
      return clone(state);
    },
    async change(_id, change) {
      writes.push(structuredClone(change));
      await wait();
      const held = gate;
      if (held) await held;
      const code = take(writeFail);
      writeFail = null;
      if (code !== null) refuse(code);
      state = apply(state, change);
      return clone(state);
    },
    async elements(id) {
      elementReads.push(id);
      // Taken when the read starts, so a read of another device started later is not held by this one.
      const held = elementsGate;
      elementsGate = null;
      const code = take(elementsFail);
      elementsFail = null;
      await wait();
      if (held) await held;
      if (code !== null) refuse(code);
      return structuredClone(elements);
    },
    async push(_id, body) {
      pushes.push(structuredClone(body));
      await wait();
      const code = take(pushFail);
      pushFail = null;
      if (code !== null) refuse(code);
      const answer = pushAnswer;
      pushAnswer = null;
      return answer ?? { ok: true };
    },
  };
}
