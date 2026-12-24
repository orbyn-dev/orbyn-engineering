import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSnapshotMock } from "../../../mock/snapshot";
import { useUi } from "../../product/state/ui";
import { installSnapshotTransport } from "./shell";
import { resetSnapshotRuntimeForTests, useSnapshot } from "./runtime";
import { SnapshotRuntime } from "./SnapshotRuntime";
import { SnapshotSettingsSection } from "./SnapshotSettingsSection";
import { macState } from "./snapshotFixture.test-support";

// The setup entry and dialog are built for Screen Recording (docs/snapshots.md). The Accessibility allow action stays
// off: the shell only reads the grant back, so these tests exercise the dialog without an Allow Accessibility button.
vi.mock("./types", async (original) => {
  const actual = await original<typeof import("./types")>();
  return { ...actual, SNAPSHOT_SETUP_AVAILABLE: true };
});

let mock: ReturnType<typeof createSnapshotMock>;

const RESTART_NOTE = "Restart Orbyn after enabling in System Settings.";

const view = () => render(<><SnapshotRuntime /><SnapshotSettingsSection /></>);

beforeEach(() => {
  useUi.setState(useUi.getInitialState(), true);
  useUi.getState().setPrefs({ snapshotEnabled: false });
  mock = createSnapshotMock({ manual: true });
  installSnapshotTransport(mock);
});

afterEach(() => {
  resetSnapshotRuntimeForTests();
  installSnapshotTransport(null);
  vi.useRealTimers();
});

describe("the setup dialog", () => {
  it("calls snapshot_setup and only shows what the shell reads back", async () => {
    mock.setState(macState({ supported: true, permissions: { screen_recording: false, accessibility: false } }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("switch", { name: "Snap Shot" }));
    const dialog = await screen.findByRole("dialog", { name: "Set up Snap Shot" });
    expect(within(dialog).getByText("Required to capture windows.")).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Allow Screen Recording" }));
    await waitFor(() => expect(mock.calls).toContainEqual({ command: "snapshot_setup", args: { action: "allow_screen_recording" } }));
    expect(within(dialog).queryByText("Granted")).toBeNull();
    expect(within(dialog).getByText("Waiting")).toBeVisible();

    act(() => {
      mock.setState({ permissions: { screen_recording: true, accessibility: false }, needs_setup: null });
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(within(dialog).getByText("Granted")).toBeVisible());
    expect(within(dialog).queryByText("Waiting")).toBeNull();
  });

  it("offers no Allow Accessibility button and no Accessibility row", async () => {
    mock.setState(macState({ supported: true, permissions: { screen_recording: true, accessibility: false }, needs_setup: "accessibility" }));
    useUi.getState().setPrefs({ snapshotIncludeAccessibility: true, snapshotEnabled: true });
    view();
    const dialog = await screen.findByRole("dialog", { name: "Set up Snap Shot" });
    expect(within(dialog).queryByRole("button", { name: "Allow Accessibility" })).toBeNull();
    expect(within(dialog).queryByText("Accessibility")).toBeNull();
    expect(mock.calls).not.toContainEqual({ command: "snapshot_setup", args: { action: "allow_accessibility" } });
    // The switch stays (the merged snapshot-settings-accessibility frame draws it) and the help text
    // says honestly what the person has to do. Nothing re-reads the grant when the page regains
    // focus with the dialog dismissed, so the copy must not claim that it does.
    expect(
      await screen.findByText(
        /Turn Orbyn on under System Settings › Privacy & Security › Accessibility; Orbyn never grants it itself\./,
      ),
    ).toBeVisible();
    expect(screen.queryByText(/reads the answer again/)).toBeNull();
  });

  it("shows the restart note until Screen Recording is granted", async () => {
    mock.setState(macState({ supported: true, permissions: { screen_recording: false, accessibility: false } }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("switch", { name: "Snap Shot" }));
    const dialog = await screen.findByRole("dialog", { name: "Set up Snap Shot" });
    expect(within(dialog).getByText(RESTART_NOTE)).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Allow Screen Recording" }));
    await waitFor(() => expect(within(dialog).getByText("Waiting")).toBeVisible());
    expect(within(dialog).getByText(RESTART_NOTE)).toBeVisible();

    act(() => {
      mock.setState({ permissions: { screen_recording: true, accessibility: false }, needs_setup: null });
      window.dispatchEvent(new Event("focus"));
    });
    await waitFor(() => expect(within(dialog).getByText("Granted")).toBeVisible());
    expect(within(dialog).queryByText(RESTART_NOTE)).toBeNull();
  });

  it("re-reads snapshot_state every 2 s while waiting for Screen Recording", async () => {
    vi.useFakeTimers();
    mock.setState(macState({ supported: true, permissions: { screen_recording: false, accessibility: false } }));
    view();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("switch", { name: "Snap Shot" }));
      await vi.advanceTimersByTimeAsync(0);
    });
    const dialog = screen.getByRole("dialog", { name: "Set up Snap Shot" });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Allow Screen Recording" }));
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(useSnapshot.getState().waitingFor).toBe("screen_recording");
    const reads = mock.calls.filter((call) => call.command === "snapshot_state").length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    expect(mock.calls.filter((call) => call.command === "snapshot_state").length).toBeGreaterThan(reads);
  });

  it("has the mac rows, the test capture, and closes with Done", async () => {
    mock.setState(macState({ supported: true, permissions: { screen_recording: true, accessibility: false }, needs_setup: null }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("switch", { name: "Snap Shot" }));
    const dialog = await screen.findByRole("dialog", { name: "Set up Snap Shot" });
    expect(within(dialog).getByText("Screen Recording")).toBeVisible();
    expect(within(dialog).queryByText("Accessibility")).toBeNull();
    expect(within(dialog).queryByText(RESTART_NOTE)).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Test capture" }));
    await waitFor(() => expect(mock.calls).toContainEqual({ command: "snapshot_setup", args: { action: "test_capture" } }));
    await user.click(within(dialog).getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog", { name: "Set up Snap Shot" })).toBeNull();
  });

  it("keeps a test capture as a dismissible draft chip when no composer is under the dialog", async () => {
    mock.setState(macState({ supported: true, permissions: { screen_recording: true, accessibility: true }, needs_setup: null }));
    useUi.getState().setPrefs({ snapshotEnabled: true });
    const user = userEvent.setup();
    view();
    await waitFor(() => expect(useSnapshot.getState().status).toBe("ready"));
    useSnapshot.getState().openSetup();
    const dialog = await screen.findByRole("dialog", { name: "Set up Snap Shot" });
    await user.click(within(dialog).getByRole("button", { name: "Test capture" }));
    mock.emit("snapshot://started", { id: "test-4" });
    mock.emit("snapshot://ready", { id: "test-4" });
    expect(await screen.findByText("Snap Shot · Safari")).toBeVisible();
    expect(screen.getByText(/Not sent yet/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Remove Snap Shot · Safari" }));
    await waitFor(() => expect(mock.calls).toContainEqual({ command: "snapshot_discard", args: { id: "test-4" } }));
  });

  it("on Windows has no permission step, describes capture border and keeps accessibility disabled with no Planned pill", async () => {
    mock.setState(macState({ supported: true, platform: "windows", permissions: { screen_recording: false, accessibility: false } }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("switch", { name: "Snap Shot" }));
    const dialog = await screen.findByRole("dialog", { name: "Set up Snap Shot" });
    expect(within(dialog).getByText("No permission required on Windows.")).toBeVisible();
    expect(within(dialog).getByText("Capture border")).toBeVisible();
    expect(within(dialog).getByText("Unavailable on Windows — image only.")).toBeVisible();
    expect(within(dialog).queryByText("Planned")).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
    expect(screen.getByRole("switch", { name: "Include accessibility text" })).toBeDisabled();
  });

  it("shows the updated Snap Shot copy and macOS local-rebuild guidance when Screen Recording is missing", async () => {
    mock.setState(macState({ supported: true, permissions: { screen_recording: false, accessibility: false }, needs_setup: "screen_recording" }));
    useUi.getState().setPrefs({ snapshotEnabled: true });
    view();
    expect(await screen.findByText("Select any window or region on screen and attach it directly to your chat.")).toBeVisible();
    expect(
      screen.getByText(
        "Screen Recording is not allowed. Allow it in System Settings, then try a capture. On a local rebuild, remove (-) and re-add (+) Orbyn Engineering.app under Privacy & Security.",
      ),
    ).toBeVisible();
  });
});
