import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useUi } from "../../product/state/ui";
import {
  DEFAULT_QUICK_LAUNCHER_SHORTCUT,
  QUICK_LAUNCHER_CONFLICT_SETTINGS_COPY,
  installLauncherTransport,
  resetLauncherShellForTests,
  resetQuickLauncherRuntimeForTests,
  useQuickLauncher,
  type LauncherTransport,
  type QuickLauncherState,
} from "./index";
import { QuickLauncherSettingsSection } from "./QuickLauncherSettingsSection";

function mockTransport(initial: Partial<QuickLauncherState> = {}) {
  let state: QuickLauncherState = {
    supported: true,
    platform: "macos",
    shortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT,
    shortcut_registered: true,
    shortcut_message: null,
    ...initial,
  };
  const calls: { command: string; args?: Record<string, unknown> }[] = [];
  const transport: LauncherTransport = {
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "quick_launcher_configure" && args) {
        state = {
          ...state,
          shortcut: (args.quick_launcher_shortcut as QuickLauncherState["shortcut"]) ?? state.shortcut,
          shortcut_registered: true,
          shortcut_message: null,
        };
      }
      if (command === "quick_launcher_setup") {
        state = { ...state, shortcut_registered: true, shortcut_message: null };
      }
      return state;
    },
    listen: async () => () => undefined,
  };
  return { transport, calls };
}

beforeEach(() => {
  useUi.setState({ quickLauncherShortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT });
});

afterEach(() => {
  resetQuickLauncherRuntimeForTests();
  resetLauncherShellForTests();
  installLauncherTransport(null);
  vi.restoreAllMocks();
});

it("quick-launcher-shortcut-failed (Settings): shows inline amber error without self-link and Try again", async () => {
  const { transport, calls } = mockTransport({
    platform: "macos",
    shortcut_registered: false,
    shortcut_message: QUICK_LAUNCHER_CONFLICT_SETTINGS_COPY,
  });
  // Keep conflict state even after initial configure call.
  const baseInvoke = transport.invoke;
  transport.invoke = async (command, args) => {
    const next = (await baseInvoke(command, args)) as QuickLauncherState;
    if (command === "quick_launcher_configure") {
      return {
        ...next,
        shortcut_registered: false,
        shortcut_message: QUICK_LAUNCHER_CONFLICT_SETTINGS_COPY,
      };
    }
    return next;
  };
  installLauncherTransport(transport);
  await useQuickLauncher.getState().start();

  render(<QuickLauncherSettingsSection />);
  expect(await screen.findByRole("heading", { name: "Quick launcher" })).toBeVisible();

  const alert = screen.getByRole("alert");
  expect(alert).toHaveTextContent(QUICK_LAUNCHER_CONFLICT_SETTINGS_COPY);
  expect(within(alert).queryByRole("link")).toBeNull();

  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(calls.some((call) => call.command === "quick_launcher_setup")).toBe(true));
  expect(screen.queryByRole("alert")).toBeNull();
});

it("shows conflict diagnostics from state.shortcut_message when a requested shortcut conflicts", async () => {
  const conflict = "Global shortcut ⌘⇧K is already used by Point and Chat — choose a new key in Settings. Previous shortcut remains active.";
  const { transport } = mockTransport({ platform: "macos", shortcut_registered: false, shortcut_message: conflict });
  const baseInvoke = transport.invoke;
  transport.invoke = async (command, args) => {
    const next = (await baseInvoke(command, args)) as QuickLauncherState;
    return command === "quick_launcher_configure" ? { ...next, shortcut_registered: false, shortcut_message: conflict } : next;
  };
  installLauncherTransport(transport);
  await useQuickLauncher.getState().start();

  render(<QuickLauncherSettingsSection />);
  expect(await screen.findByRole("alert")).toHaveTextContent(conflict);
  expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
});

it("shows Ctrl+Shift+K on Windows and lets the user record a new shortcut", async () => {
  const { transport, calls } = mockTransport({ platform: "windows", shortcut_registered: true });
  installLauncherTransport(transport);
  await useQuickLauncher.getState().start();

  render(<QuickLauncherSettingsSection />);
  expect(await screen.findByText("Ctrl")).toBeVisible();
  expect(screen.getByText("Shift")).toBeVisible();
  expect(screen.getByText("K")).toBeVisible();

  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Change" }));
  const recorder = screen.getByRole("group", { name: "Quick launcher shortcut recorder" });
  await user.keyboard("{Control>}{Shift>}l{/Shift}{/Control}");

  await waitFor(() =>
    expect(calls.some((call) =>
      call.command === "quick_launcher_configure"
      && (call.args?.quick_launcher_shortcut as { key?: string; mod?: boolean; shift?: boolean } | undefined)?.key === "l",
    )).toBe(true),
  );
  expect(recorder).not.toBeInTheDocument();
});

it("renders nothing when the desktop shell bridge is absent", async () => {
  installLauncherTransport(null);
  await useQuickLauncher.getState().start();
  const { container } = render(<QuickLauncherSettingsSection />);
  expect(container.firstChild).toBeNull();
});

it("ignores out-of-order responses and surfaces configure errors while refreshing state", async () => {
  const pendingConfigureResolvers: Array<(state: QuickLauncherState) => void> = [];
  const refreshedState: QuickLauncherState = {
    supported: true,
    platform: "macos",
    shortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT,
    shortcut_registered: false,
    shortcut_message: QUICK_LAUNCHER_CONFLICT_SETTINGS_COPY,
  };
  let configureCount = 0;
  let stateCount = 0;

  const transport: LauncherTransport = {
    invoke: (command) => {
      if (command === "quick_launcher_state") {
        stateCount += 1;
        if (stateCount === 1) {
          return Promise.resolve({
            supported: true,
            platform: "macos",
            shortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT,
            shortcut_registered: true,
            shortcut_message: null,
          });
        }
        return Promise.resolve(refreshedState);
      }
      if (command === "quick_launcher_configure") {
        configureCount += 1;
        if (configureCount === 1) {
          return new Promise<QuickLauncherState>((resolve) => {
            pendingConfigureResolvers.push(resolve);
          });
        }
        return Promise.reject(new Error("BAD_KEY: Unsupported launcher key"));
      }
      return Promise.resolve(refreshedState);
    },
    listen: async () => () => undefined,
  };

  installLauncherTransport(transport);
  await useQuickLauncher.getState().start({ configure: false });

  render(<QuickLauncherSettingsSection />);

  // Start request #1 (slow), then trigger request #2 (rejects and refreshes state).
  const firstPending = useQuickLauncher.getState().configureNow();
  await useQuickLauncher.getState().configureNow();

  // Resolving stale request #1 must not clobber the error or refreshed state from request #2.
  pendingConfigureResolvers[0]?.({
    supported: true,
    platform: "macos",
    shortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT,
    shortcut_registered: true,
    shortcut_message: null,
  });
  await firstPending;

  const errorNote = await screen.findByText("BAD_KEY: Unsupported launcher key");
  expect(errorNote).toBeVisible();
  expect(errorNote).toHaveAttribute("role", "alert");
  expect(useQuickLauncher.getState().state?.shortcut_registered).toBe(false);
});

it("allows Tab/Shift+Tab navigation without trapping focus", async () => {
  const { transport } = mockTransport({ platform: "macos", shortcut_registered: true });
  installLauncherTransport(transport);
  await useQuickLauncher.getState().start();

  render(<><button>Before</button><QuickLauncherSettingsSection /><button>After</button></>);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Change" }));

  const recorder = screen.getByRole("group", { name: "Quick launcher shortcut recorder" });
  const cancelButton = screen.getByRole("button", { name: "Cancel" });
  expect(recorder).toHaveFocus();

  await user.tab();
  expect(cancelButton).toHaveFocus();

  await user.tab({ shift: true });
  expect(recorder).toHaveFocus();

  await user.tab({ shift: true });
  expect(screen.getByRole("button", { name: "Before" })).toHaveFocus();
  await user.tab();
  expect(recorder).toHaveFocus();
  await user.tab();
  expect(cancelButton).toHaveFocus();
  await user.tab();
  expect(screen.getByRole("button", { name: "After" })).toHaveFocus();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(useUi.getState().quickLauncherShortcut).toEqual(DEFAULT_QUICK_LAUNCHER_SHORTCUT);
});

it("lets Enter and Space activate Cancel and restores focus to Change", async () => {
  const { transport } = mockTransport({ platform: "macos", shortcut_registered: true });
  installLauncherTransport(transport);
  await useQuickLauncher.getState().start();

  render(<QuickLauncherSettingsSection />);
  const user = userEvent.setup();

  await user.click(await screen.findByRole("button", { name: "Change" }));
  await user.tab();
  expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(screen.queryByRole("group", { name: "Quick launcher shortcut recorder" })).toBeNull();
  expect(screen.getByRole("button", { name: "Change" })).toHaveFocus();

  await user.click(screen.getByRole("button", { name: "Change" }));
  await user.tab();
  expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
  await user.keyboard(" ");
  expect(screen.queryByRole("group", { name: "Quick launcher shortcut recorder" })).toBeNull();
  expect(screen.getByRole("button", { name: "Change" })).toHaveFocus();
});

it("cancels recording on Escape and restores focus to Change", async () => {
  const { transport } = mockTransport({ platform: "macos", shortcut_registered: true });
  installLauncherTransport(transport);
  await useQuickLauncher.getState().start();

  render(<QuickLauncherSettingsSection />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Change" }));

  const recorder = screen.getByRole("group", { name: "Quick launcher shortcut recorder" });
  expect(recorder).toHaveFocus();

  await user.keyboard("{Escape}");
  expect(recorder).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Change" })).toHaveFocus();
});

it("captures a valid shortcut and restores focus to Change", async () => {
  const { transport, calls } = mockTransport({ platform: "macos", shortcut_registered: true });
  installLauncherTransport(transport);
  await useQuickLauncher.getState().start();

  render(<QuickLauncherSettingsSection />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Change" }));

  const recorder = screen.getByRole("group", { name: "Quick launcher shortcut recorder" });
  expect(recorder).toHaveFocus();

  await user.keyboard("{Meta>}{Shift>}j{/Shift}{/Meta}");
  await waitFor(() =>
    expect(calls.some((call) =>
      call.command === "quick_launcher_configure"
      && (call.args?.quick_launcher_shortcut as { key?: string; mod?: boolean; shift?: boolean } | undefined)?.key === "j",
    )).toBe(true),
  );
  expect(recorder).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Change" })).toHaveFocus();
});
