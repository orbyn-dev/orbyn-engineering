// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSnapshotMock } from "../../../mock/snapshot";
import { useUi } from "../../product/state/ui";
import { installSnapshotTransport } from "./shell";
import { resetSnapshotRuntimeForTests, useSnapshot } from "./runtime";
import { DEFAULT_SETTINGS, recordingTarget, sourceOf, takeOf } from "./snapshotFixture.test-support";

let mock: ReturnType<typeof createSnapshotMock>;

beforeEach(() => {
  useUi.setState(useUi.getInitialState(), true);
  mock = createSnapshotMock({ manual: true });
  installSnapshotTransport(mock);
});

afterEach(() => {
  resetSnapshotRuntimeForTests();
  installSnapshotTransport(null);
  vi.useRealTimers();
});

const start = async () => {
  await useSnapshot.getState().start();
};

describe("the feature gate in the runtime", () => {
  it("hides everything with no bridge and sends no request", async () => {
    installSnapshotTransport(null);
    const fetch = vi.spyOn(globalThis, "fetch");
    await start();
    expect(useSnapshot.getState().status).toBe("hidden");
    expect(fetch).not.toHaveBeenCalled();
    expect(mock.calls).toEqual([]);
  });

  it("hides everything when snapshot_state throws", async () => {
    installSnapshotTransport({
      async invoke() {
        throw new Error("not this build");
      },
      async listen() {
        return () => undefined;
      },
    });
    await start();
    expect(useSnapshot.getState().status).toBe("hidden");
    expect(useSnapshot.getState().state).toBeNull();
  });

  it("hides everything when the shell answers supported:false", async () => {
    mock.setState({ supported: false });
    await start();
    expect(useSnapshot.getState().status).toBe("hidden");
  });
});

describe("settings", () => {
  it("sends the full settings once on start, with the contract defaults", async () => {
    await start();
    expect(useSnapshot.getState().status).toBe("ready");
    expect(mock.configured).toHaveLength(1);
    expect(mock.configured[0]).toEqual(DEFAULT_SETTINGS);
  });

  it("sends the full settings on every change", async () => {
    await start();
    const changes = [
      [{ snapshotEnabled: false }, { snapshot_enabled: false }],
      [{ snapshotEnabled: true }, { snapshot_enabled: true }],
      [{ snapshotIncludeAccessibility: true }, { snapshot_include_accessibility: true }],
      [{ snapshotPlaySound: false }, { snapshot_play_sound: false }],
      [{ snapshotSound: "camera-shutter" as const }, { snapshot_sound: "camera-shutter" }],
      [{ snapshotFlash: false }, { snapshot_flash: false }],
      [{ snapshotAnimations: false }, { snapshot_animations: false }],
      [{ snapshotExcludedApps: ["com.example.vault"] as string[] }, { snapshot_excluded_apps: ["com.example.vault"] }],
      [{ snapshotShortcut: { kind: "chord" as const, key: "k", mod: true, shift: true, alt: false, ctrl: false } }, { snapshot_shortcut: { kind: "chord", key: "k", mod: true, shift: true, alt: false, ctrl: false } }],
    ] as const;
    for (const [change, expected] of changes) {
      const before = mock.configured.length;
      useUi.getState().setPrefs(change);
      await vi.waitFor(() => expect(mock.configured.length).toBeGreaterThan(before));
      const sent = mock.configured.at(-1)!;
      expect(Object.keys(sent).sort()).toEqual(Object.keys(DEFAULT_SETTINGS).sort());
      expect(sent).toMatchObject(expected);
    }
  });

  it("shows the shell's answer, never its own guess", async () => {
    mock.setState({ shortcut_registered: false, shortcut_message: "Another app uses Cmd+Shift+9." });
    await start();
    expect(useSnapshot.getState().state?.shortcut_registered).toBe(false);
    expect(useSnapshot.getState().state?.shortcut_message).toBe("Another app uses Cmd+Shift+9.");
  });
});

describe("capturing", () => {
  it("starts only from the button or the requested event", async () => {
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    mock.emit("snapshot://started", { id: "stray" });
    mock.emit("snapshot://state_changed");
    expect(mock.calls.some((call) => call.command === "snapshot_capture")).toBe(false);

    const { target } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    mock.emit("snapshot://requested");
    await vi.waitFor(() => expect(mock.calls.some((call) => call.command === "snapshot_capture")).toBe(true));
  });

  it("starts one capture when the button is clicked twice before the shell answers", async () => {
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await Promise.all([
      useSnapshot.getState().captureFromPerson(),
      useSnapshot.getState().captureFromPerson(),
    ]);
    expect(mock.calls.filter((call) => call.command === "snapshot_capture")).toHaveLength(1);
  });

  it("does not capture while the setting is off", async () => {
    useUi.getState().setPrefs({ snapshotEnabled: false });
    await start();
    const { target } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    mock.emit("snapshot://requested");
    expect(useUi.getState().toasts.at(-1)?.action?.label).toBe("Open Point and Chat");
    await Promise.resolve();
    expect(mock.calls.some((call) => call.command === "snapshot_capture")).toBe(false);
  });

  it("takes the capture on ready and attaches it directly to the target while focusing composer", async () => {
    const selection = { x: -700, y: 30, width: 640, height: 480, toggle: true, key: "1234567890abcdef" };
    mock.setTake(takeOf({ selection }));
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const rec = recordingTarget();
    useSnapshot.getState().registerTarget(rec.target);
    await useSnapshot.getState().captureFromPerson();
    const id = useSnapshot.getState().capture?.id;
    expect(id).toBeTruthy();
    mock.emit("snapshot://ready", { id });
    await vi.waitFor(() => expect(rec.delivered).toHaveLength(1));
    expect(rec.delivered[0]).toMatchObject({ selection });
    expect(rec.delivered[0]).not.toHaveProperty("source.selection");
    expect(rec.focusCalls).toBe(1);
    expect(mock.calls.map((call) => call.command)).toEqual(
      expect.arrayContaining(["snapshot_capture", "snapshot_take"]),
    );
    expect(rec.delivered[0]).toMatchObject({ name: "Snap Shot · Safari.png", source: expect.objectContaining({ app_name: "Safari" }) });
    expect(rec.phases.at(-1)).toBeNull();
    expect(useUi.getState().toasts.at(-1)?.text).toBe(
      "Captured Safari · it is a draft in Fix login redirect. Nothing is sent until you send it.",
    );
    expect(useUi.getState().toasts.at(-1)?.kind).toBe("done");
  });

  it.each(["capture", "take", "picker", "setup"])("forgets text revoked while %s is pending, even if enabled again", async (when) => {
    useUi.setState({ snapshotEnabled: true, snapshotIncludeAccessibility: true });
    const take = takeOf({ source: sourceOf({ accessible_text: "private" }) });
    let complete!: () => void;
    const gate = new Promise<void>((resolve) => { complete = resolve; });
    mock.setState({ permissions: { screen_recording: true, accessibility: true }, needs_setup: null });
    const taking = vi.fn();
    installSnapshotTransport({
      async invoke(command, args) {
        if (command === "snapshot_take") {
          taking();
          await gate;
          return take;
        }
        return mock.invoke(command, args);
      },
      listen: (event, handler) => mock.listen(event, handler),
    });
    await start();
    const { target, delivered } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    const runtime = useSnapshot.getState();
    const picker = when === "picker" ? runtime.pickForPointChat() : null;
    if (when === "setup") await runtime.testCapture();
    else if (!picker) await runtime.captureFromPerson();
    await vi.waitFor(() => expect(mock.calls.some((call) => call.command === "snapshot_capture")).toBe(true));
    const id = "snap-1";
    if (when !== "capture") {
      mock.emit("snapshot://ready", { id });
      await vi.waitFor(() => expect(taking).toHaveBeenCalledOnce());
    }
    useUi.setState({ snapshotIncludeAccessibility: false });
    useUi.setState({ snapshotIncludeAccessibility: true });
    if (when === "capture") mock.emit("snapshot://ready", { id });
    complete();
    const picked = await picker;
    const result = () => picked ?? useSnapshot.getState().testDraft ?? delivered[0];
    await vi.waitFor(() => expect(result()).toMatchObject({ captureId: id, source: { app_name: "Safari" } }));
    expect(result()).not.toHaveProperty("source.accessible_text");
    if (picked) URL.revokeObjectURL(picked.preview);
    if (picker || when === "setup") expect(delivered).toHaveLength(0);
  });

  it("discards an in-flight capture when its original composer disappears before ready", async () => {
    mock.setTake(takeOf());
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const first = recordingTarget();
    const unregister = useSnapshot.getState().registerTarget(first.target);
    await useSnapshot.getState().captureFromPerson();
    const id = useSnapshot.getState().capture!.id;
    unregister();
    const next = recordingTarget();
    useSnapshot.getState().registerTarget(next.target);
    mock.emit("snapshot://ready", { id });
    await Promise.resolve();
    expect(first.delivered).toEqual([]);
    expect(next.delivered).toEqual([]);
    expect(mock.calls).toContainEqual({ command: "snapshot_discard", args: { id } });
  });

  it("ignores late events for a discarded id", async () => {
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target, delivered } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    const id = useSnapshot.getState().capture!.id;
    await useSnapshot.getState().discard(id);
    const toasts = useUi.getState().toasts.length;
    mock.emit("snapshot://ready", { id });
    mock.emit("snapshot://failed", { id, reason: "capture_error" });
    mock.emit("snapshot://excluded", { id, app_name: "1Password" });
    await Promise.resolve();
    expect(useUi.getState().toasts).toHaveLength(toasts);
    expect(delivered).toEqual([]);
    expect(useSnapshot.getState().capture).toBeNull();
    expect(mock.calls).toContainEqual({ command: "snapshot_discard", args: { id } });
  });

  it("settles a failure that arrives before snapshot_capture answers the id", async () => {
    const base = createSnapshotMock({ manual: true });
    installSnapshotTransport({
      async invoke(command, args) {
        if (command === "snapshot_capture") {
          base.emit("snapshot://started", { id: "snap-early" });
          base.emit("snapshot://failed", { id: "snap-early", reason: "permission" });
          return { id: "snap-early" };
        }
        return base.invoke(command, args);
      },
      listen: (event, handler) => base.listen(event, handler),
    });
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target, phases } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    expect(useSnapshot.getState().capture).toBeNull();
    expect(phases.at(-1)).toBeNull();
    expect(useUi.getState().toasts.at(-1)?.text).toContain("Screen Recording is not allowed");
    expect(useUi.getState().toasts.at(-1)?.kind).toBe("failed");
  });

  it("replays a ready that arrived before snapshot_capture answered the id", async () => {
    const base = createSnapshotMock({ manual: true, take: takeOf() });
    installSnapshotTransport({
      async invoke(command, args) {
        if (command === "snapshot_capture") {
          base.emit("snapshot://started", { id: "snap-early" });
          base.emit("snapshot://ready", { id: "snap-early" });
          return { id: "snap-early" };
        }
        return base.invoke(command, args);
      },
      listen: (event, handler) => base.listen(event, handler),
    });
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target, delivered, phases } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    await vi.waitFor(() => expect(delivered).toHaveLength(1));
    expect(delivered[0]).toMatchObject({ captureId: "snap-early", source: expect.objectContaining({ app_name: "Safari" }) });
    expect(useSnapshot.getState().capture).toBeNull();
    expect(phases.at(-1)).toBeNull();
  });

  it("offers Screen Recording setup from a permission failure now that setup is built", async () => {
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    mock.emit("snapshot://failed", { id: useSnapshot.getState().capture!.id, reason: "permission" });
    await vi.waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toContain("Screen Recording is not allowed"));
    expect(useUi.getState().toasts.at(-1)?.action?.label).toBe("Open System Settings");
  });

  it("keeps test selections out of an active composer and discards them on retry and close", async () => {
    mock.setTake(takeOf());
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target, delivered } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().testCapture();
    expect(mock.calls.at(-1)).toEqual(expect.objectContaining({ command: "snapshot_capture" }));
    mock.emit("snapshot://started", { id: "snap-1" });
    mock.emit("snapshot://ready", { id: "snap-1" });
    await vi.waitFor(() => expect(useSnapshot.getState().testDraft?.captureId).toBe("snap-1"));
    expect(delivered).toHaveLength(0);
    await useSnapshot.getState().testCapture();
    expect(mock.calls).toContainEqual({ command: "snapshot_discard", args: { id: "snap-1" } });
    useSnapshot.getState().closeSetup();
    expect(mock.calls).toContainEqual({ command: "snapshot_discard", args: { id: "snap-2" } });
    useSnapshot.getState().openSetup();
    await useSnapshot.getState().testCapture();
    mock.emit("snapshot://ready", { id: "snap-2" });
    mock.emit("snapshot://ready", { id: "snap-3" });
    await vi.waitFor(() => expect(useSnapshot.getState().testDraft?.captureId).toBe("snap-3"));
    expect(mock.calls).not.toContainEqual({ command: "snapshot_take", args: { id: "snap-2" } });
    useSnapshot.getState().closeSetup();
    expect(useSnapshot.getState().testDraft).toBeNull();
    expect(delivered).toHaveLength(0);
  });

  it("flashes for 120 ms when a capture is ready", async () => {
    vi.useFakeTimers();
    mock.setTake(takeOf());
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    const id = useSnapshot.getState().capture!.id;
    mock.emit("snapshot://ready", { id });
    await vi.waitFor(() => expect(useSnapshot.getState().flashing).toBe(true));
    await vi.advanceTimersByTimeAsync(120);
    expect(useSnapshot.getState().flashing).toBe(false);
  });
});

describe("failures and exclusions", () => {
  const cases = [
    ["permission", "Screen Recording is not allowed"],
    ["no_window", "No window to capture"],
    ["region_empty", "No visible app in this area"],
    ["region_unverified", "Couldn’t verify this area"],
    ["region_display", "Display changed"],
    ["region_capture", "macOS couldn’t capture this area"],
    ["region_crop", "Selection bounds changed"],
    ["too_large", "That window is too large"],
    ["timeout", "The capture timed out"],
    ["capture_error", "Could not capture"],
  ] as const;

  it.each(cases)("says what a %s failure means", async (reason, title) => {
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target, delivered } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    const id = useSnapshot.getState().capture!.id;
    mock.emit("snapshot://failed", { id, reason });
    await vi.waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toContain(title));
    expect(useUi.getState().toasts.at(-1)?.kind).toBe("failed");
    expect(delivered).toEqual([]);
    expect(useSnapshot.getState().capture).toBeNull();
  });

  it("clears the capture only for an excluded event that names it", async () => {
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target, phases } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    const id = useSnapshot.getState().capture!.id;
    const toasts = useUi.getState().toasts.length;
    mock.emit("snapshot://excluded", { id: "another-capture", app_name: "1Password" });
    await Promise.resolve();
    expect(useSnapshot.getState().capture?.id).toBe(id);
    expect(phases.at(-1)).toBe("capturing");
    expect(useUi.getState().toasts).toHaveLength(toasts);

    mock.emit("snapshot://excluded", { id, app_name: "1Password" });
    await vi.waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toContain("Not captured: 1Password"));
    expect(useSnapshot.getState().capture).toBeNull();
    expect(phases.at(-1)).toBeNull();
  });

  it("names only the excluded app, never the window", async () => {
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    mock.emit("snapshot://excluded", { app_name: "1Password", window_title: "Private vault" });
    await vi.waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toContain("Not captured: 1Password"));
    expect(useUi.getState().toasts.at(-1)?.text).not.toContain("Private vault");
    expect(useUi.getState().toasts.at(-1)?.action?.label).toBe("Open Settings");
  });

  it("clears the capturing state silently on snapshot://cancelled with no error toast", async () => {
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target, phases } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    const id = useSnapshot.getState().capture!.id;
    const toastsBefore = useUi.getState().toasts.length;

    mock.emit("snapshot://cancelled", { id });
    expect(useSnapshot.getState().capture).toBeNull();
    expect(phases.at(-1)).toBeNull();
    expect(useUi.getState().toasts).toHaveLength(toastsBefore);
  });

  it("surfaces structured shell diagnostic message on snapshot://failed", async () => {
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    const id = useSnapshot.getState().capture!.id;

    mock.emit("snapshot://failed", { id, reason: "capture_error", message: "SCScreenshotManager failed: stream busy" });
    await vi.waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toContain("SCScreenshotManager failed: stream busy"));
  });

  it("strips noisy trailing internal diagnostic brackets from permission and capture_error toasts", async () => {
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    useSnapshot.getState().registerTarget(recordingTarget().target);

    await useSnapshot.getState().captureFromPerson();
    mock.emit("snapshot://failed", {
      id: useSnapshot.getState().capture!.id,
      reason: "permission",
      message: "Screen Recording permission is required in System Settings. [CGPreflightScreenCaptureAccess: Screen Recording TCC access not granted]",
    });
    await vi.waitFor(() =>
      expect(useUi.getState().toasts.at(-1)?.text).toBe("Screen Recording is not allowed. Screen Recording permission is required in System Settings."),
    );
    expect(useUi.getState().toasts.at(-1)?.action?.label).toBe("Open System Settings");

    await useSnapshot.getState().captureFromPerson();
    mock.emit("snapshot://failed", {
      id: useSnapshot.getState().capture!.id,
      reason: "capture_error",
      message: "Window capture could not start. [SCShareableContent::get: declined]",
    });
    await vi.waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toBe("Could not capture. Window capture could not start."));

    await useSnapshot.getState().captureFromPerson();
    mock.emit("snapshot://failed", {
      id: useSnapshot.getState().capture!.id,
      reason: "permission",
      message: "[CGPreflightScreenCaptureAccess: denied]",
    });
    await vi.waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toContain("macOS has not allowed Screen Recording for Orbyn."));
  });

  it("surfaces a capture failure toast and delivers nothing when snapshot_take returns invalid base64", async () => {
    mock.setTake(takeOf({ png_base64: "%%%not-base64%%%" }));
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target, delivered, phases } = recordingTarget();
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await vi.waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toContain("Could not capture"));
    expect(useUi.getState().toasts.at(-1)?.kind).toBe("failed");
    expect(delivered).toHaveLength(0);
    expect(useSnapshot.getState().capture).toBeNull();
    expect(phases.at(-1)).toBeNull();
  });
});

describe("the no-thread composer", () => {
  it("says the capture went to the new-thread composer", async () => {
    mock.setTake(takeOf());
    await start();
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() => expect(useSnapshot.getState().state?.enabled).toBe(true));
    const { target, delivered } = recordingTarget("draft", "new-thread composer");
    useSnapshot.getState().registerTarget(target);
    await useSnapshot.getState().captureFromPerson();
    mock.emit("snapshot://ready", { id: useSnapshot.getState().capture!.id });
    await vi.waitFor(() => expect(delivered).toHaveLength(1));
    expect(useUi.getState().toasts.at(-1)?.text).toBe(
      "Captured Safari · no thread is open, so it is a draft in the new-thread composer. Nothing is sent.",
    );
  });
});

describe("the mock's accessibleText option", () => {
  it("adds the text to the complete default source instead of replacing it", async () => {
    const plain = createSnapshotMock({ manual: true });
    const withText = createSnapshotMock({ manual: true, accessibleText: "Email" });
    const normal = (await plain.invoke("snapshot_take", { id: "a" })) as { source: Record<string, unknown> };
    const taken = (await withText.invoke("snapshot_take", { id: "a" })) as { source: Record<string, unknown> };
    expect(taken.source).toEqual({ ...normal.source, accessible_text: "Email" });
    expect(Object.keys(taken.source)).toContain("app_name");
  });
});

describe("Point and Chat panel", () => {
  it.each(["cancelled", "excluded", "failed", "ready"] as const)("handles %s before the capture ID without a composer or toast", async (event) => {
    const selection = { x: -50, y: 82, width: 200, height: 32, key: "1234567890abcdef", toggle: true };
    const base = createSnapshotMock({ manual: true, state: {
      permissions: { screen_recording: true, accessibility: false }, needs_setup: null,
    } });
    installSnapshotTransport({
      async invoke(command, args) {
        if (command === "snapshot_capture") {
          base.emit(`snapshot://${event}`, { id: "early", reason: "permission", message: "private" });
          return { id: "early" };
        }
        if (command === "snapshot_take") return { ...await base.invoke(command, args) as object, selection };
        return base.invoke(command, args);
      },
      listen: (name, handler) => base.listen(name, handler),
    });
    await start();
    const pick = useSnapshot.getState().pickForPointChat;
    const pending = pick();
    await expect(pick()).rejects.toThrow("Finish the current selection");
    if (event === "cancelled") await expect(pending).resolves.toBeNull();
    else if (event === "ready") {
      const draft = await pending;
      expect(draft?.captureId).toBe("early");
      expect(draft?.selection).toEqual(selection);
      URL.revokeObjectURL(draft!.preview);
    } else await expect(pending).rejects.toThrow(event === "excluded" ? /password manager/ : /Screen Recording/);
    expect(useUi.getState().toasts).toHaveLength(0);
  });

  it("discards a picker with a missing terminal event and allows another selection", async () => {
    mock.setState({ permissions: { screen_recording: true, accessibility: false }, needs_setup: null });
    await start();
    vi.useFakeTimers();
    const pick = useSnapshot.getState().pickForPointChat;
    const expired = expect(pick()).rejects.toThrow("timed out");
    await vi.advanceTimersByTimeAsync(130_000);
    await expired;
    expect(mock.calls).toContainEqual({ command: "snapshot_discard", args: { id: "snap-1" } });
    const next = pick();
    await vi.advanceTimersByTimeAsync(0);
    mock.emit("snapshot://ready", { id: "snap-1" });
    mock.emit("snapshot://ready", { id: "snap-2" });
    const draft = await next;
    expect(draft?.captureId).toBe("snap-2");
    URL.revokeObjectURL(draft!.preview);
  });

  it("hands global requests to the active panel and refuses missing permission before capture", async () => {
    await start();
    const runtime = useSnapshot.getState();
    const open = vi.fn();
    const stale = runtime.registerPointChat(vi.fn());
    const stop = runtime.registerPointChat(open);
    stale();
    mock.emit("snapshot://requested", {});
    expect(open).toHaveBeenCalledOnce();
    await expect(runtime.pickForPointChat()).rejects.toThrow("Screen Recording");
    stop();
    mock.emit("snapshot://requested", {});
    expect(open).toHaveBeenCalledOnce();
    expect(mock.calls).toContainEqual({ command: "menubar_action", args: { action: { type: "open_orbyn" } } });
    expect(useUi.getState().toasts.at(-1)?.text).toContain("Open a chat");
    expect(mock.calls.some(({ command }) => command === "snapshot_capture")).toBe(false);
  });
});
