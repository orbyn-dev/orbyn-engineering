import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { LimitsOverview } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import {
  DEFAULT_QUICK_LAUNCHER_SHORTCUT,
  installLauncherTransport,
  resetLauncherShellForTests,
  resetQuickLauncherRuntimeForTests,
  useQuickLauncher,
  type LauncherTransport,
} from "./index";
import { MenubarPopover } from "./MenubarPopover";
import { NOW, makeApproval as makeBaseApproval, makeProject, makeThread, minsAgo } from "./tests/test-support";

const makeApproval = (threadId: string) => makeBaseApproval(threadId, "Run tests");

beforeEach(() => {
  useWorkspace.setState({
    projects: { data: [makeProject("p1", "orbyn-engineering"), makeProject("p2", "orbyn-planner")], error: null, loading: false },
    threads: {},
    approvals: { data: [], error: null, loading: false },
  });
});

afterEach(() => {
  resetQuickLauncherRuntimeForTests();
  resetLauncherShellForTests();
  installLauncherTransport(null);
  vi.restoreAllMocks();
});

it("menubar-popover: draws Needs you, Running, today's Finished (capped at 3), plan usage, footer, and zero inline approve controls", async () => {
  useWorkspace.setState({
    threads: {
      t1: makeThread("t1", "Project icon picker", "p1", minsAgo(2), "awaiting_approval"),
      t2: makeThread("t2", "Fix login redirect", "p1", minsAgo(14), "running"),
      t3: makeThread("t3", "Crew: usage report", "p2", minsAgo(3), "running"),
      t4: makeThread("t4", "Usage cost filters", "p1", minsAgo(60), null, "completed"),
      t5: makeThread("t5", "Second finished", "p1", minsAgo(70), null, "completed"),
      t6: makeThread("t6", "Third finished", "p2", minsAgo(80), null, "failed"),
      t7: makeThread("t7", "Fourth finished capped", "p2", minsAgo(90), null, "completed"),
    },
    approvals: { data: [makeApproval("t1")], error: null, loading: false },
  });

  const limits: LimitsOverview = {
    pooled: [],
    unavailable: [],
    engines: [
      {
        engine: "codex",
        checked_at: minsAgo(1),
        limits: {},
        plan: "Pro",
        windows: [{ id: "secondary", label: "Weekly limit", used_percent: 38, window_minutes: 10080, resets_at: null }],
      },
    ],
  };

  const onFocusThread = vi.fn();
  const onOpenOrbyn = vi.fn();
  const onOpenQuickLauncher = vi.fn();
  const onNewThread = vi.fn();
  const onQuit = vi.fn();
  const user = userEvent.setup();

  render(
    <MenubarPopover
      platform="macos"
      shortcutRegistered={true}
      loadLimits={async () => limits}
      now={NOW}
      onFocusThread={onFocusThread}
      onOpenOrbyn={onOpenOrbyn}
      onOpenQuickLauncher={onOpenQuickLauncher}
      onNewThread={onNewThread}
      onQuit={onQuit}
    />,
  );

  const dialog = screen.getByRole("dialog", { name: "Orbyn menu" });
  expect(within(dialog).getByText("2 running · 1 needs you").closest("[data-tone]")).toHaveAttribute("data-tone", "waiting");
  expect(within(dialog).getByText("Needs you")).toBeVisible();
  expect(within(dialog).getByText("Running")).toBeVisible();
  expect(within(dialog).getByText("Finished")).toBeVisible();
  expect(within(dialog).getByText("orbyn-engineering · Waiting for approval")).toBeVisible();
  expect(within(dialog).getByText("orbyn-engineering · Running")).toBeVisible();
  expect(within(dialog).getByText("orbyn-planner · Running")).toBeVisible();
  expect(within(dialog).getByText("Usage cost filters")).toBeVisible();
  expect(within(dialog).getByLabelText("Failed").closest(".menubar-glyph")).toHaveAttribute("data-kind", "failed");
  expect(within(dialog).getAllByLabelText("Finished")[0]?.closest(".menubar-glyph")).toHaveAttribute("data-kind", "finished");
  expect(within(dialog).queryByText("Fourth finished capped")).toBeNull();
  expect(within(dialog).queryByRole("button", { name: /Approve/i })).toBeNull();
  expect(within(dialog).queryByRole("button", { name: /Answer/i })).toBeNull();

  await waitFor(() => expect(within(dialog).getByText("Pro · 38% of weekly limit")).toBeVisible());

  const quickJump = within(dialog).getByRole("button", { name: /Search chats/ });
  expect(quickJump).toHaveTextContent("⌘⇧K");
  await user.click(quickJump);
  expect(onOpenQuickLauncher).toHaveBeenCalledTimes(1);

  await user.click(within(dialog).getByRole("button", { name: /Project icon picker/ }));
  expect(onFocusThread).toHaveBeenCalledWith("t1");

  await user.click(within(dialog).getByRole("button", { name: /Open Orbyn/ }));
  expect(onOpenOrbyn).toHaveBeenCalledTimes(1);
  await user.click(within(dialog).getByRole("button", { name: /New chat/ }));
  expect(onNewThread).toHaveBeenCalledTimes(1);
  await user.click(within(dialog).getByRole("button", { name: /Quit Orbyn/ }));
  expect(onQuit).toHaveBeenCalledTimes(1);
});

it("menubar-popover-empty: shows muted empty line, Free / local engines when local-only, and keeps Finished and footer", async () => {
  useWorkspace.setState({
    threads: {
      t4: makeThread("t4", "Usage cost filters", "p1", minsAgo(60), null, "completed"),
    },
  });

  render(
    <MenubarPopover
      platform="windows"
      shortcutRegistered={true}
      loadLimits={async () => ({ pooled: [], engines: [], unavailable: [] })}
      now={NOW}
    />,
  );

  const dialog = screen.getByRole("dialog", { name: "Orbyn menu" });
  expect(within(dialog).getByText("Nothing is running").closest("[data-tone]")).toHaveAttribute("data-tone", "idle");
  expect(within(dialog).getByText("No chats need attention.")).toBeVisible();
  expect(within(dialog).getByText("Finished")).toBeVisible();
  expect(within(dialog).getByText("Usage cost filters")).toBeVisible();
  await waitFor(() => expect(within(dialog).getByText("Free / local engines")).toBeVisible());
  expect(within(dialog).getByText("Ctrl+O")).toBeVisible();
  expect(within(dialog).getByText("Ctrl+N")).toBeVisible();
  expect(within(dialog).getByText("Ctrl+Shift+K")).toBeVisible();
  expect(within(dialog).getByText("Ctrl+,")).toBeVisible();
  expect(within(dialog).getByText("Ctrl+Q")).toBeVisible();
});

it("quick-launcher-shortcut-failed (popover): shows Search chats with no shortcut when unregistered and working pill when running", async () => {
  useWorkspace.setState({
    threads: {
      t2: makeThread("t2", "Fix login redirect", "p1", minsAgo(14), "running"),
    },
  });
  const onOpenQuickLauncher = vi.fn();
  const user = userEvent.setup();

  render(
    <MenubarPopover
      platform="macos"
      shortcutRegistered={false}
      usageText="Pro · 38% of weekly limit"
      now={NOW}
      onOpenQuickLauncher={onOpenQuickLauncher}
    />,
  );

  const dialog = screen.getByRole("dialog", { name: "Orbyn menu" });
  expect(within(dialog).getByText("1 running").closest("[data-tone]")).toHaveAttribute("data-tone", "working");
  const row = within(dialog).getByRole("button", { name: /Search chats/ });
  expect(row).toHaveTextContent("no shortcut");
  await user.click(row);
  expect(onOpenQuickLauncher).toHaveBeenCalledTimes(1);
});

it("refreshes plan usage on menubar://opened and window focus, aborting prior in-flight requests", async () => {
  const listeners = new Map<string, (payload: unknown) => void>();
  const transport: LauncherTransport = {
    invoke: async () => ({
      supported: true,
      platform: "macos",
      shortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT,
      shortcut_registered: true,
      shortcut_message: null,
    }),
    listen: async (event, handler) => {
      listeners.set(event, handler);
      return () => {
        listeners.delete(event);
      };
    },
  };
  installLauncherTransport(transport);
  await useQuickLauncher.getState().start({ configure: false });

  const signals: AbortSignal[] = [];
  const resolvers: Array<(value: LimitsOverview) => void> = [];
  const loadLimits = vi.fn((signal?: AbortSignal) => {
    if (signal) signals.push(signal);
    return new Promise<LimitsOverview>((resolve) => {
      resolvers.push(resolve);
    });
  });

  render(<MenubarPopover platform="macos" shortcutRegistered={true} loadLimits={loadLimits} now={NOW} />);

  await waitFor(() => expect(listeners.has("menubar://opened")).toBe(true));
  expect(loadLimits).toHaveBeenCalledTimes(1);
  expect(signals[0]?.aborted).toBe(false);

  // Opening the popover again aborts the stale request and starts a fresh fetch.
  listeners.get("menubar://opened")?.(null);
  await waitFor(() => expect(loadLimits).toHaveBeenCalledTimes(2));
  expect(signals[0]?.aborted).toBe(true);
  expect(signals[1]?.aborted).toBe(false);

  resolvers[1]?.({
    pooled: [],
    unavailable: [],
    engines: [
      {
        engine: "codex",
        checked_at: minsAgo(1),
        limits: {},
        plan: "Pro",
        windows: [{ id: "secondary", label: "Weekly limit", used_percent: 42, window_minutes: 10080, resets_at: null }],
      },
    ],
  });
  await waitFor(() => expect(screen.getByText("Pro · 42% of weekly limit")).toBeVisible());

  // Focusing the popover window also refreshes plan usage.
  window.dispatchEvent(new Event("focus"));
  await waitFor(() => expect(loadLimits).toHaveBeenCalledTimes(3));
  resolvers[2]?.({ pooled: [], unavailable: [], engines: [] });
  await waitFor(() => expect(screen.getByText("Free / local engines")).toBeVisible());
});

it("renders Plan usage progress meter, reset label, warn/danger tones, and hides meter when local-only", async () => {
  const resetsAt = new Date(2026, 11, 10, 9, 0, 0).toISOString();
  const makeLimits = (usedPercent: number): LimitsOverview => ({
    pooled: [],
    unavailable: [],
    engines: [
      {
        engine: "codex",
        checked_at: minsAgo(1),
        limits: {},
        plan: "Pro",
        windows: [{ id: "secondary", label: "Weekly limit", used_percent: usedPercent, window_minutes: 10080, resets_at: resetsAt }],
      },
    ],
  });

  const { rerender } = render(
    <MenubarPopover platform="macos" shortcutRegistered={true} loadLimits={async () => makeLimits(85)} now={NOW} />,
  );

  const warnBar = await screen.findByRole("progressbar", { name: "Plan usage" });
  expect(warnBar).toHaveAttribute("aria-valuenow", "85");
  expect(warnBar).toHaveAttribute("aria-valuemin", "0");
  expect(warnBar).toHaveAttribute("aria-valuemax", "100");
  expect(warnBar).toHaveAttribute("data-tone", "warn");
  expect(screen.getByText("Pro")).toBeVisible();
  expect(screen.getByText("Resets Thu 09:00")).toBeVisible();

  rerender(<MenubarPopover platform="macos" shortcutRegistered={true} usageText="Pro · 95% of weekly limit" now={NOW} />);
  const dangerBar = screen.getByRole("progressbar", { name: "Plan usage" });
  expect(dangerBar).toHaveAttribute("aria-valuenow", "95");
  expect(dangerBar).toHaveAttribute("data-tone", "danger");

  rerender(<MenubarPopover platform="macos" shortcutRegistered={true} usageText="Free / local engines" now={NOW} />);
  expect(screen.queryByRole("progressbar")).toBeNull();
  expect(screen.getByText("Free / local engines")).toBeVisible();
});

it("triggers Settings… action via callback or open_settings_quick_launcher command", async () => {
  const onOpenSettings = vi.fn();
  const user = userEvent.setup();
  const { unmount } = render(
    <MenubarPopover
      platform="macos"
      shortcutRegistered={true}
      usageText="Free / local engines"
      now={NOW}
      onOpenSettings={onOpenSettings}
    />,
  );

  const settingsBtn = screen.getByRole("button", { name: /Settings…/ });
  expect(settingsBtn).toHaveTextContent("⌘,");
  await user.click(settingsBtn);
  expect(onOpenSettings).toHaveBeenCalledTimes(1);
  unmount();

  const invoke = vi.fn(async (cmd: string, _args?: Record<string, unknown>) => {
    if (cmd === "quick_launcher_state") {
      return {
        supported: true,
        platform: "windows",
        shortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT,
        shortcut_registered: true,
        shortcut_message: null,
      };
    }
    return undefined;
  });
  installLauncherTransport({ invoke, listen: async () => () => {} });
  await useQuickLauncher.getState().start({ configure: false });

  render(<MenubarPopover platform="windows" shortcutRegistered={true} usageText="Free / local engines" now={NOW} />);
  const winSettingsBtn = screen.getByRole("button", { name: /Settings…/ });
  expect(winSettingsBtn).toHaveTextContent("Ctrl+,");
  await user.click(winSettingsBtn);

  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("menubar_action", { action: { type: "open_settings_quick_launcher" } }),
  );
});

it("offers Point and Chat on macOS even without a registered shortcut", async () => {
  const runAction = vi.fn().mockResolvedValue(undefined);
  useQuickLauncher.setState({ runAction });
  render(<MenubarPopover platform="macos" shortcutRegistered={false} usageText="Free" now={NOW} />);
  await userEvent.setup().click(screen.getByRole("button", { name: "Point and Chat" }));
  expect(runAction).toHaveBeenCalledWith({ type: "point_and_chat" });
});

it("UX-491 & UX-492: preserves Retry focus across failure/recovery and matches 5-hour window copy", async () => {
  const user = userEvent.setup();
  let attempt = 0;
  let releaseSecond!: () => void;
  const loadLimits = vi.fn(async (): Promise<LimitsOverview> => {
    attempt += 1;
    if (attempt === 1) throw new Error("Synthetic limits failure");
    if (attempt === 2) {
      await new Promise<void>((resolve) => { releaseSecond = resolve; });
      throw new Error("Still unavailable");
    }
    return {
      pooled: [], unavailable: [],
      engines: [{ engine: "codex", checked_at: minsAgo(1), limits: {}, plan: "Pro",
        windows: [{ id: "primary", label: "5 hours", used_percent: 42, window_minutes: 300, resets_at: null }] }],
    };
  });

  render(<MenubarPopover platform="macos" shortcutRegistered={true} loadLimits={loadLimits} now={NOW} />);
  const status = await screen.findByRole("status");
  expect(status).toHaveAttribute("aria-live", "polite");
  expect(within(status).getByText("Plan usage unavailable")).toBeVisible();
  expect(screen.queryByText("Free / local engines")).toBeNull();

  // Retry -> repeated failure keeps focus on the Retry button during and after the request.
  const retry = screen.getByRole("button", { name: "Retry" });
  retry.focus();
  await user.click(retry);
  expect(retry).toHaveFocus();
  expect(retry).toHaveAttribute("aria-busy", "true");
  expect(retry).toHaveAttribute("aria-disabled", "true");
  releaseSecond();
  await waitFor(() => expect(retry).not.toHaveAttribute("aria-busy"));
  expect(retry).toHaveFocus();

  // Retry -> recovery displays 5-hour window copy and moves focus off the unmounted Retry button.
  await user.click(retry);
  expect(await screen.findByText("Pro · 42% of 5-hour limit")).toBeVisible();
  expect(screen.queryByText(/weekly limit/i)).toBeNull();
  expect(screen.queryByRole("button", { name: /Retry/ })).toBeNull();
  await waitFor(() => expect(screen.getByRole("button", { name: /Open Orbyn/ })).toHaveFocus());
});
