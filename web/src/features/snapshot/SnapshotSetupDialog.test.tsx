import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSnapshotMock } from "../../../mock/snapshot";
import { useUi } from "../../product/state/ui";
import { installSnapshotTransport } from "./shell";
import { resetSnapshotRuntimeForTests, useSnapshot } from "./runtime";
import { SnapshotRuntime } from "./SnapshotRuntime";
import { SnapshotSettingsSection } from "./SnapshotSettingsSection";
import { useSnapshotDraftFlow } from "./useSnapshotDraftFlow";
import { PointAndChatTip } from "../onboarding/pointAndChat/PointAndChatTip";
import { macState } from "./snapshotFixture.test-support";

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
  it.each([
    "Cmd+Shift+K is already used by Quick Launcher. Previous shortcut remains active.",
    "Another app uses Option+Space.",
  ])("keeps both shortcut warnings accurate until retry succeeds — %s", async (message) => {
    mock.setState(macState({ shortcut_registered: false, shortcut_message: message }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("switch", { name: "Point and Chat" }));
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    const fallback = "You can still use Point and Chat from the File menu or the composer.";
    expect(within(dialog).getByText(`${message} ${fallback}`)).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Done" }));
    const activeHint = "Press it in any app to capture. At least one modifier key.";
    expect(screen.queryByText(activeHint)).toBeNull();
    expect(screen.getByText("Choose another shortcut or try again.")).toBeVisible();
    expect(screen.getByText(fallback)).toHaveTextContent(`${message} ${fallback}`);
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(activeHint)).toBeVisible();
    expect(screen.queryByText(fallback)).toBeNull();
  });

  it("calls snapshot_setup and only shows what the shell reads back", async () => {
    mock.setState(macState({ supported: true, permissions: { screen_recording: false, accessibility: false } }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("switch", { name: "Point and Chat" }));
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    expect(within(dialog).getByText("Required to capture a window or area.")).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Open System Settings" }));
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
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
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

  it("checks again without capturing or reopening System Settings", async () => {
    mock.setState(macState({ supported: true, permissions: { screen_recording: false, accessibility: false } }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("switch", { name: "Point and Chat" }));
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    await user.click(within(dialog).getByRole("button", { name: "Open System Settings" }));
    await waitFor(() => expect(within(dialog).getByText("Waiting")).toBeVisible());

    act(() => {
      mock.setState({ permissions: { screen_recording: true, accessibility: false }, needs_setup: null });

    });
    await user.click(within(dialog).getByRole("button", { name: "Check again" }));
    expect(await within(dialog).findByText("Granted")).toBeVisible();
    expect(mock.calls.filter(({ command }) => command === "snapshot_setup")).toHaveLength(1);
    expect(mock.calls.some(({ command }) => command === "snapshot_capture")).toBe(false);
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
      fireEvent.click(screen.getByRole("switch", { name: "Point and Chat" }));
      await vi.advanceTimersByTimeAsync(0);
    });
    const dialog = screen.getByRole("dialog", { name: "Set up Point and Chat" });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Open System Settings" }));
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
    await user.click(await screen.findByRole("switch", { name: "Point and Chat" }));
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    expect(within(dialog).getByText("Screen Recording")).toBeVisible();
    expect(within(dialog).queryByText("Accessibility")).toBeNull();
    expect(within(dialog).queryByText(RESTART_NOTE)).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Test selection" }));
    await waitFor(() => expect(mock.calls).toContainEqual(expect.objectContaining({ command: "snapshot_capture" })));
    await user.click(within(dialog).getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog", { name: "Set up Point and Chat" })).toBeNull();
  });

  it("keeps a test capture as a dismissible draft chip when no composer is under the dialog", async () => {
    mock.setState(macState({ supported: true, permissions: { screen_recording: true, accessibility: true }, needs_setup: null }));
    useUi.getState().setPrefs({ snapshotEnabled: true });
    const user = userEvent.setup();
    view();
    await waitFor(() => expect(useSnapshot.getState().status).toBe("ready"));
    useSnapshot.getState().openSetup();
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    await user.click(within(dialog).getByRole("button", { name: "Test selection" }));
    mock.emit("snapshot://started", { id: "snap-1" });
    mock.emit("snapshot://ready", { id: "snap-1" });
    expect(await screen.findByText("Point and Chat · Safari")).toBeVisible();
    expect(screen.getByText("Your test stays on this device.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Discard" }));
    await waitFor(() => expect(mock.calls).toContainEqual({ command: "snapshot_discard", args: { id: "snap-1" } }));
  });

  it("on Windows has no permission step, describes capture border and keeps accessibility disabled with no Planned pill", async () => {
    mock.setState(macState({ supported: true, platform: "windows", permissions: { screen_recording: false, accessibility: false } }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("switch", { name: "Point and Chat" }));
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    expect(within(dialog).getByText("No permission required on Windows.")).toBeVisible();
    expect(within(dialog).getByText("Capture border")).toBeVisible();
    expect(within(dialog).getByText("Unavailable on Windows — image only.")).toBeVisible();
    expect(within(dialog).queryByText("Planned")).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
    expect(screen.getByRole("switch", { name: "Include accessibility text" })).toBeDisabled();
  });

  it("shows the updated Point and Chat copy and macOS local-rebuild guidance when Screen Recording is missing", async () => {
    mock.setState(macState({ supported: true, permissions: { screen_recording: false, accessibility: false }, needs_setup: "screen_recording" }));
    useUi.getState().setPrefs({ snapshotEnabled: true });
    view();
    expect(await screen.findByText("Click a window or drag around an area. Your selection goes into a draft.")).toBeVisible();
    expect(
      screen.getByText(
        "Screen Recording is not allowed. Allow it in System Settings, then try a capture. On a local rebuild, remove (-) and re-add (+) Orbyn Engineering.app under Privacy & Security.",
      ),
    ).toBeVisible();
  });

  it("UX-179: explains why optional text is unavailable on macOS while preserving skip and no Allow Accessibility button", async () => {
    mock.setState(macState({ supported: true, permissions: { screen_recording: true, accessibility: false }, needs_setup: null }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("switch", { name: "Point and Chat" }));
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    expect(within(dialog).getByText("Optional text")).toBeVisible();
    expect(within(dialog).getByText(/Unavailable because macOS Accessibility is not enabled for Orbyn\./)).toBeVisible();
    expect(within(dialog).getByText("Optional")).toBeVisible();
    expect(within(dialog).queryByRole("button", { name: "Allow Accessibility" })).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Not now" })).toBeEnabled();
    expect(within(dialog).getByRole("button", { name: "Done" })).toBeEnabled();

    act(() => {
      mock.setState({ permissions: { screen_recording: true, accessibility: true }, needs_setup: null });
      window.dispatchEvent(new Event("focus"));
    });
    expect(await within(dialog).findByText("Available")).toBeVisible();
    expect(within(dialog).getByText(/macOS Accessibility is enabled\./)).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Not now" }));
    expect(screen.queryByRole("dialog", { name: "Set up Point and Chat" })).toBeNull();
  });

  it("UX-467: omits unregistered shortcut hints in toolbar button, composer menu item and tip while keeping click access", async () => {
    mock.setState(macState({ supported: true, enabled: true, shortcut_registered: false, shortcut_message: "Another app uses Option+Space.", permissions: { screen_recording: true, accessibility: true }, needs_setup: null }));
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await useSnapshot.getState().start();
    const user = userEvent.setup();
    function Harness({ menu }: { menu: boolean }) {
      const flow = useSnapshotDraftFlow({ kind: "draft", threadId: null, label: "new", menu, receive: async () => undefined });
      return <>{flow.button}</>;
    }
    const toolbar = render(<Harness menu={false} />);
    const btn = screen.getByRole("button", { name: "Point and Chat" });
    expect(btn).toHaveAttribute("title", "Point and Chat");
    expect(btn.querySelector(".snapshot-button-hint")).toBeNull();
    await user.click(btn);
    await waitFor(() => expect(mock.calls.some((call) => call.command === "snapshot_capture")).toBe(true));
    toolbar.unmount();

    const menuView = render(<Harness menu />);
    const item = screen.getByRole("menuitem", { name: "Point and Chat" });
    expect(item).toHaveAttribute("title", "Point and Chat");
    expect(item.textContent).toBe("Point and Chat");
    expect(item.querySelector("kbd")).toBeNull();
    menuView.unmount();

    useSnapshot.setState({ target: { kind: "draft", label: "new", receive: vi.fn(), phase: vi.fn() } });
    render(<PointAndChatTip />);
    const tip = screen.getByRole("region", { name: "Point and Chat tip" });
    expect(tip).not.toHaveTextContent("⌥ Space");
    expect(tip.querySelector("kbd")).toBeNull();
    expect(within(tip).getByRole("button", { name: "Try Point and Chat" })).toBeEnabled();
  });
});
