/** One capture at a time. Keep pixels and optional text local until explicit Send. */
import { create } from "zustand";
import { navigate } from "../../product/state/route";
import { useUi } from "../../product/state/ui";
import { readSnapShotGate, snapshotTransport, type SnapShotClient } from "./shell";
import {
  EXCLUDED_TEXT,
  withoutAccessibleText,
  FAILURE_COPY,
  SNAPSHOT_EVENTS,
  fileOfTake,
  snapshotSettingsOf,
  type SnapShotDraft,
  type SnapShotEventName,
  type SnapShotEventPayload,
  type SnapShotFailureReason,
  type SnapShotSetupAction,
  type SnapShotState,
  type SnapShotTarget,
  type SnapShotTake,
} from "./types";

// Give the native 120-second interactive picker time to publish its terminal event.
const PICKER_EVENT_TIMEOUT_MS = 125_000;
const FLASH_MS = 120;
const TOAST_MS = 6000;
const MAX_BUFFERED_EVENT_IDS = 16;
const BUFFERED_EVENT_TTL_MS = 10_000;

type SetupFocus = "all" | "accessibility";
type WaitingFor = "screen_recording" | "accessibility" | null;

interface Capture { id: string; target: SnapShotTarget; textConsent: number | null }
interface BufferedEvent { at: number; events: { event: SnapShotEventName; payload: unknown }[] }

interface SnapshotRuntimeState {
  status: "idle" | "hidden" | "ready";
  client: SnapShotClient | null;
  state: SnapShotState | null;
  target: SnapShotTarget | null;
  capture: Capture | null;
  setupOpen: boolean;
  setupFocus: SetupFocus;
  waitingFor: WaitingFor;
  testCaptureWorked: boolean;
  testDraft: SnapShotDraft | null;
  flashing: boolean;
  start(): Promise<void>;
  refreshState(): Promise<void>;
  configureNow(): Promise<void>;
  registerTarget(target: SnapShotTarget | null): () => void;
  registerPointChat(callback: () => void): () => void;
  pickForPointChat(): Promise<SnapShotDraft | null>;
  captureFromPerson(): Promise<void>;
  discard(id: string): Promise<void>;
  receiveEvent(event: SnapShotEventName, payload?: unknown): void;
  openSetup(focus?: SetupFocus): void;
  closeSetup(): void;
  setupAction(action: SnapShotSetupAction): Promise<void>;
  testCapture(): Promise<void>;
  removeTestText(): void;
}

let started: Promise<void> | null = null;
let configureQueue: Promise<void> = Promise.resolve();
let unlisten: (() => void)[] = [];
let unsubscribePrefs: (() => void) | null = null;
let flashTimer: ReturnType<typeof setTimeout> | null = null;
/** The settings the runtime last put on the wire, so a re-render or another pref does not resend them. */
let sent = "";
// Undefined while waiting for the shell to return the test capture ID.
let testId: string | null | undefined = null;
let testGeneration = 0;
// Re-enabling accessibility only authorizes future captures, including when a
// native capture or take is still pending.
let textGeneration = 0;
let testTextConsent: number | null = null;
const currentTextConsent = () => useUi.getState().snapshotIncludeAccessibility ? textGeneration : null;
let captureInFlight = false;
let pointChat: (() => void) | null = null;
let picker: { id: string; finish(event: SnapShotEventName, reason: unknown): void } | null = null;
let stateSeq = 0;

let discardedIds = new Set<string>();
let bufferedEvents = new Map<string, BufferedEvent>();
let quietPreview = false;

/** Drops expired buffers and keeps only the newest ids; events may arrive before `snapshot_capture` names the id. */
const pruneBufferedEvents = (at = Date.now()): void => {
  for (const [id, entry] of bufferedEvents) {
    if (at - entry.at >= BUFFERED_EVENT_TTL_MS) bufferedEvents.delete(id);
  }
  while (bufferedEvents.size > MAX_BUFFERED_EVENT_IDS) {
    const oldest = bufferedEvents.keys().next().value;
    if (oldest === undefined) break;
    bufferedEvents.delete(oldest);
  }
};

const bufferEvent = (id: string, event: SnapShotEventName, payload: unknown): void => {
  pruneBufferedEvents();
  const entry = bufferedEvents.get(id);
  if (entry) entry.events.push({ event, payload });
  else bufferedEvents.set(id, { at: Date.now(), events: [{ event, payload }] });
  pruneBufferedEvents();
};

const takeBufferedEvents = (id: string): { event: SnapShotEventName; payload: unknown }[] => {
  pruneBufferedEvents();
  const entry = bufferedEvents.get(id);
  bufferedEvents.delete(id);
  return entry?.events ?? [];
};

const settleBufferedEvents = (id: string): void => {
  bufferedEvents.delete(id);
};

const settingsNow = () => snapshotSettingsOf(useUi.getState());
const serialized = () => JSON.stringify(settingsNow());

const toast = (text: string, kind: "done" | "failed" = "done", action?: { label: string; run(): void }) =>
  quietPreview ? 0 : useUi.getState().pushToast(text, kind, action, { durationMs: TOAST_MS });

/** The dev-only preview draws a frame without the toast that precedes it; the app never sets this. */
export function setSnapshotPreviewQuiet(quiet: boolean): void {
  quietPreview = quiet;
}

const INTERNAL_DIAGNOSTIC_SUFFIX = /\s*\[[A-Za-z0-9_.:]+:[^\]]*\]\s*$/;

const sanitizeFailureDetail = (detail?: string): string =>
  typeof detail === "string" ? detail.trim().replace(INTERNAL_DIAGNOSTIC_SUFFIX, "").trim() : "";

const failureToast = (reason: SnapShotFailureReason, detail?: string) => {
  const copy = FAILURE_COPY[reason] ?? FAILURE_COPY.capture_error;
  const action = copy.action === "allow_screen_recording"
    ? { label: "Open System Settings", run: () => void useSnapshot.getState().setupAction("allow_screen_recording") }
    : copy.action === "setup"
      ? { label: "Set up Point and Chat…", run: () => useSnapshot.getState().openSetup("all") }
      : undefined;
  const cleaned = sanitizeFailureDetail(detail);
  const body = cleaned !== "" && (reason === "capture_error" || reason === "permission") ? cleaned : copy.body;
  toast(`${copy.title}. ${body}`, "failed", action);
};

const flash = () => {
  if (!useUi.getState().snapshotFlash) return;
  const reduced = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
  if (reduced) return;
  if (flashTimer) clearTimeout(flashTimer);
  useSnapshot.setState({ flashing: true });
  flashTimer = setTimeout(() => {
    flashTimer = null;
    useSnapshot.setState({ flashing: false });
  }, FLASH_MS);
};

export const useSnapshot = create<SnapshotRuntimeState>((set, get) => ({
  status: "idle",
  client: null,
  state: null,
  target: null,
  capture: null,
  setupOpen: false,
  setupFocus: "all",
  waitingFor: null,
  testCaptureWorked: false,
  testDraft: null,
  flashing: false,

  async start() {
    if (started) return started;
    started = (async () => {
      if (get().status !== "idle") return;
      // Retain the platform for the plugin explanation, without exposing a capture client.
      const gate = await readSnapShotGate((state) => set({ state }));
      if (!gate) {
        set({ status: "hidden" });
        const stop = await snapshotTransport()?.listen("snapshot://requested", () => {
          get().receiveEvent("snapshot://requested");
        }).catch(() => undefined);
        if (stop) unlisten.push(stop);
        return;
      }
      unsubscribePrefs = useUi.subscribe((state, previous) => {
        if (previous.snapshotIncludeAccessibility && !state.snapshotIncludeAccessibility) {
          textGeneration++;
          get().removeTestText();
        }
        if (get().status !== "ready") return;
        const next = serialized();
        if (next === sent) return;
        sent = next;
        void get().configureNow();
      });
      set({ status: "ready", client: gate.client, state: gate.state });
      const stops: (() => void)[] = [];
      for (const event of SNAPSHOT_EVENTS) {
        try {
          stops.push(await gate.client.on(event, (payload) => get().receiveEvent(event, payload)));
        } catch {
          // A shell that cannot carry events still answers the commands; the shortcut path is simply absent.
        }
      }
      unlisten = stops;
      sent = serialized();
      await get().configureNow();
      // Only auto-open setup on boot when the user explicitly opted into Accessibility text that is not yet granted.
      const state = get().state;
      if (state?.enabled && state.needs_setup === "accessibility") get().openSetup("accessibility");
    })();
    return started;
  },

  async refreshState() {
    const { client, status } = get();
    if (!client || status !== "ready") return;
    const seq = ++stateSeq;
    try {
      const state = await client.state();
      if (seq !== stateSeq) return;
      set({ state, status: state.supported ? "ready" : "hidden" });
    } catch {
      // A failed read changes nothing; the next focus or state_changed reads again.
    }
  },

  registerTarget(target) {
    const old = get();
    if (old.capture && old.capture.target !== target) void old.discard(old.capture.id);
    set({ target });
    return () => {
      const current = get();
      if (current.target !== target) return;
      set({ target: null });
      if (current.capture?.target === target) void get().discard(current.capture.id);
    };
  },

  registerPointChat(callback) {
    pointChat = callback;
    return () => {
      if (pointChat === callback) pointChat = null;
    };
  },

  async pickForPointChat() {
    const { status, client, capture } = get();
    if (!client || status !== "ready") throw new Error("Point and Chat requires the Orbyn desktop app.");
    if (capture || testId !== null || captureInFlight) throw new Error("Finish the current selection first.");
    const textConsent = currentTextConsent();
    captureInFlight = true;
    try {
      const state = await client.state().catch(() => null);
      if (!state?.supported) throw new Error("Point and Chat is unavailable on this device.");
      if (!state.enabled || !useUi.getState().snapshotEnabled) throw new Error("Enable Point and Chat in Plugins.");
      if (state.platform === "macos" && !state.permissions.screen_recording) {
        throw new Error("Allow Screen Recording in System Settings.");
      }
      const result = await client.capture().catch(() => null);
      if (!result) throw new Error("Could not start the selection. Try again.");
      const { id } = result;
      const ready = await new Promise<boolean>((resolve, reject) => {
        const deadline = setTimeout(() => {
          picker = null;
          void get().discard(id);
          reject(new Error("The selection timed out. Try again."));
        }, PICKER_EVENT_TIMEOUT_MS);
        picker = {
          id,
          finish(event, reason) {
            if (event === "snapshot://started") return;
            clearTimeout(deadline);
            picker = null;
            settleBufferedEvents(id);
            if (event === "snapshot://ready") resolve(true);
            else if (event === "snapshot://cancelled") resolve(false);
            else if (event === "snapshot://excluded") reject(new Error(EXCLUDED_TEXT));
            else if (reason === "permission") reject(new Error("Allow Screen Recording in System Settings."));
            else if (typeof reason === "string" && Object.hasOwn(FAILURE_COPY, reason)) {
              const copy = FAILURE_COPY[reason as SnapShotFailureReason];
              reject(new Error(`${copy.title}. ${copy.body}`));
            } else reject(new Error("Could not capture the selection. Try again."));
          },
        };
        for (const held of takeBufferedEvents(id)) get().receiveEvent(held.event, held.payload);
      });
      if (!ready) return null;
      try {
        return draftFromTake(id, await client.take(id), textConsent);
      } catch {
        await client.discard(id).catch(() => undefined);
        throw new Error("Could not read the selection. Try again.");
      }
    } finally {
      captureInFlight = false;
    }
  },

  async captureFromPerson() {
    const { status, client, state, capture, target } = get();
    if (status !== "ready" || !client || !state?.enabled || !useUi.getState().snapshotEnabled || capture || testId !== null || captureInFlight || !target) return;
    const textConsent = currentTextConsent();
    captureInFlight = true;
    try {
      pruneBufferedEvents();
      const { id } = await client.capture();
      if (get().target !== target) {
        settleBufferedEvents(id);
        await client.discard(id).catch(() => undefined);
        return;
      }
      set({ capture: { id, target, textConsent } });
      target.phase("capturing");
      // The shell emits `started` and a fast `failed` before `snapshot_capture` answers the id; replay them now.
      for (const held of takeBufferedEvents(id)) get().receiveEvent(held.event, held.payload);
    } catch {
      failureToast("capture_error");
    } finally {
      captureInFlight = false;
    }
  },

  async discard(id) {
    discardedIds.add(id);
    settleBufferedEvents(id);
    const { client, capture, target } = get();
    if (capture?.id === id) set({ capture: null });
    const test = get().testDraft;
    if (test?.captureId === id) {
      URL.revokeObjectURL(test.preview);
      set({ testDraft: null, testCaptureWorked: false });
    }
    if (capture?.id === id) target?.phase(null);
    if (!client) return;
    await client.discard(id).catch(() => undefined);
  },

  receiveEvent(event, payload) {
    const data = (typeof payload === "object" && payload !== null ? payload : {}) as SnapShotEventPayload;
    const id = typeof data.id === "string" ? data.id : null;
    if (id !== null && discardedIds.has(id)) {
      settleBufferedEvents(id);
      return;
    }
    const runtime = get();
    if (event === "snapshot://requested") {
      const enabled = runtime.status === "ready" && runtime.state?.enabled && useUi.getState().snapshotEnabled;
      if (enabled && pointChat) pointChat();
      else if (enabled && runtime.target) void runtime.captureFromPerson();
      else {
        void snapshotTransport()?.invoke("menubar_action", { action: { type: "open_orbyn" } }).catch(() => undefined);
        if (enabled) {
          toast("Open a chat to use Point and Chat.", "done", {
            label: "Set up Point and Chat…", run: () => get().openSetup(),
          });
        } else {
          toast("Point and Chat is unavailable. Check your plugin settings.", "failed", {
            label: "Open Point and Chat", run: () => navigate({ name: "plugins", plugin: "snap_shot" }),
          });
        }
      }
      return;
    }
    if (event === "snapshot://state_changed") {
      void runtime.refreshState();
      return;
    }
    if (picker && picker.id === id) {
      picker.finish(event, data.reason);
      return;
    }
    const current = runtime.capture;
    if (event === "snapshot://excluded") {
      if (id !== null && current?.id !== id && id !== testId) {
        if (current === null) bufferEvent(id, event, payload);
        return;
      }
      if (id !== null) settleBufferedEvents(id);
      else if (current) settleBufferedEvents(current.id);
      testId = null;
      const name = typeof data.app_name === "string" ? data.app_name : null;
      current?.target.phase(null);
      set({ capture: null });
      toast(
        name ? `Not captured: ${name}. ${EXCLUDED_TEXT}` : EXCLUDED_TEXT,
        "failed",
        { label: "Open Settings", run: () => navigate({ name: "settings", section: "safety", row: "protected-apps" }) },
      );
      return;
    }
    if (id === null) return;
    if (current?.id !== id && id !== testId) {
      if (current === null) bufferEvent(id, event, payload);
      return;
    }
    if (event === "snapshot://cancelled") {
      testId = null;
      settleBufferedEvents(id);
      if (current) current.target.phase(null);
      set({ capture: null });
      return;
    }
    if (event === "snapshot://failed") {
      testId = null;
      settleBufferedEvents(id);
      if (current) current.target.phase(null);
      set({ capture: null });
      const reason = typeof data.reason === "string" ? data.reason : "capture_error";
      const message = typeof data.message === "string" ? data.message : undefined;
      failureToast(reason, message);
      return;
    }
    if (event !== "snapshot://ready") return;
    const wasTest = id === testId;
    testId = null;
    settleBufferedEvents(id);
    void takeAndDeliver(id, wasTest ? null : current?.target ?? null, wasTest ? testGeneration : null,
      wasTest ? testTextConsent : current?.textConsent ?? null);
  },

  openSetup(focus = "all") {
    set({ setupOpen: true, setupFocus: focus });
    void get().refreshState();
  },

  closeSetup() {
    if (testId) void get().discard(testId);
    testId = null;
    testGeneration++;
    const draft = get().testDraft;
    if (draft) void get().discard(draft.captureId);
    set({ setupOpen: false, waitingFor: null, testCaptureWorked: false });
  },

  async setupAction(action) {
    // The shell's `allow_accessibility` only reads the grant back; no Accessibility prompt is offered yet.
    if (action === "allow_accessibility") return;
    const { client } = get();
    if (!client) return;
    if (action === "test_capture") {
      await get().testCapture();
      return;
    }
    try {
      const answer = await client.setup(action);
      set({ state: answer });
      if (action === "allow_screen_recording") {
        set({ waitingFor: answer.permissions.screen_recording ? null : "screen_recording" });
      }
      if (!answer.supported) set({ status: "hidden" });
    } catch {
      // The dialog keeps showing the last state it read; nothing is claimed.
    }
  },

  async testCapture() {
    const { client, state } = get();
    if (!client || get().capture || !state?.enabled || !useUi.getState().snapshotEnabled) return;
    if (testId !== null || captureInFlight) return;
    const previous = get().testDraft;
    if (previous) void get().discard(previous.captureId);
    const generation = ++testGeneration;
    testTextConsent = currentTextConsent();
    testId = undefined;
    set({ testCaptureWorked: false, testDraft: null });
    try {
      const { id } = await client.capture();
      if (generation !== testGeneration) {
        await get().discard(id);
        return;
      }
      testId = id;
      for (const held of takeBufferedEvents(id)) get().receiveEvent(held.event, held.payload);
    } catch {
      if (generation !== testGeneration) return;
      testId = null;
      failureToast("capture_error");
    }
  },

  removeTestText() {
    const draft = get().testDraft;
    if (draft) set({ testDraft: { ...draft, source: withoutAccessibleText(draft.source) } });
  },

  async configureNow() {
    const { client, status } = get();
    if (!client || status !== "ready") return;
    const settings = settingsNow();
    configureQueue = configureQueue.then(async () => {
      const seq = ++stateSeq;
      try {
        const state = await client.configure(settings);
        if (seq !== stateSeq) return;
        set({ state, status: state.supported ? "ready" : "hidden" });
      } catch {
        // The shell keeps what it had; the state still says what it last read.
      }
    });
    await configureQueue;
  },
}));

function draftFromTake(id: string, take: SnapShotTake, consent: number | null): SnapShotDraft {
  const file = fileOfTake(take);
  const source = consent !== null && consent === currentTextConsent() ? take.source : withoutAccessibleText(take.source);
  return { captureId: id, name: take.name, file, source, preview: URL.createObjectURL(file),
    ...(take.selection && { selection: take.selection }) };
}

/** Runs one ready capture through take and into the target. */
async function takeAndDeliver(id: string, target: SnapShotTarget | null, generation: number | null, textConsent: number | null) {
  const wasTest = generation !== null;
  const superseded = () => discardedIds.has(id) || (wasTest ? generation !== testGeneration : useSnapshot.getState().capture?.id !== id);
  const client = useSnapshot.getState().client;
  if (!client) return;
  let take;
  try {
    take = await client.take(id);
  } catch {
    if (superseded()) return;
    if (!wasTest) useSnapshot.setState({ capture: null });
    target?.phase(null);
    failureToast("capture_error");
    return;
  }
  if (superseded()) return;
  if (target && useSnapshot.getState().target !== target) {
    await useSnapshot.getState().discard(id);
    return;
  }
  let draft: SnapShotDraft;
  try {
    draft = draftFromTake(id, take, textConsent);
  } catch {
    if (!wasTest) useSnapshot.setState({ capture: null });
    target?.phase(null);
    failureToast("capture_error");
    return;
  }
  if (wasTest) useSnapshot.setState({ testCaptureWorked: true });
  else useSnapshot.setState({ capture: null });
  target?.phase(null);
  flash();
  if (target) await deliver(draft, target);
  else if (wasTest) useSnapshot.setState({ testDraft: draft });
  else URL.revokeObjectURL(draft.preview);
}

async function deliver(draft: SnapShotDraft, destination: SnapShotTarget) {
  const { captureId: id, preview } = draft;
  try {
    await destination.receive(draft);
    if (useSnapshot.getState().target === destination) {
      destination.focus?.();
    }
    const app = draft.source.app_name;
    toast(
      destination.kind === "draft"
        ? `Captured ${app} · no thread is open, so it is a draft in the new-thread composer. Nothing is sent.`
        : `Captured ${app} · it is a draft in ${destination.label}. Nothing is sent until you send it.`,
    );
  } catch {
    URL.revokeObjectURL(preview);
    await useSnapshot.getState().discard(id);
    failureToast("capture_error");
  }
}

/** Forgets the runtime between tests: listeners, queued settings, pending drafts and the flash timer. */
export function resetSnapshotRuntimeForTests(): void {
  unlisten.forEach((stop) => stop());
  unlisten = [];
  unsubscribePrefs?.();
  unsubscribePrefs = null;
  if (flashTimer) clearTimeout(flashTimer);
  flashTimer = null;
  started = null;
  configureQueue = Promise.resolve();
  sent = "";
  testId = null;
  captureInFlight = false;
  pointChat = null;
  picker = null;
  stateSeq = 0;
  testGeneration++;
  discardedIds = new Set<string>();
  bufferedEvents = new Map<string, BufferedEvent>();
  quietPreview = false;
  useSnapshot.setState(useSnapshot.getInitialState(), true);
}
