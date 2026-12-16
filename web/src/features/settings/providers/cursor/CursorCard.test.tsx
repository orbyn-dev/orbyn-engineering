import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CursorAuthStatus, EngineStatus } from "../../../../api/types";
import type { InstanceStore } from "../ProviderInstances";
import { CursorCard } from "./CursorCard";

const {
  getCursorAuthStatus,
  startCursorBrowserLogin,
  logoutCursorAuth,
  cancelCursorAuth,
  refreshEngines,
} = vi.hoisted(() => ({
  getCursorAuthStatus: vi.fn(),
  startCursorBrowserLogin: vi.fn(),
  logoutCursorAuth: vi.fn(),
  cancelCursorAuth: vi.fn(),
  refreshEngines: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("../../api", () => ({
  api: {
    getCursorAuthStatus,
    startCursorBrowserLogin,
    logoutCursorAuth,
    cancelCursorAuth,
  },
}));

vi.mock("../../../../product/state/workspace", () => ({
  useWorkspace: (selector: (state: { refreshEngines: typeof refreshEngines; engines: { data: EngineStatus[] } }) => unknown) =>
    selector({ refreshEngines, engines: { data: [] } }),
}));

function makeEngine(overrides: Partial<EngineStatus> = {}): EngineStatus {
  return {
    id: "cursor",
    name: "Grok Build (Cursor)",
    tier: "acp",
    installed: true,
    version: "1.5.5",
    latest: null,
    support: "supported",
    auth: "logged_out",
    account: null,
    path: "/usr/local/bin/cursor-agent",
    problem: null,
    start_issue: null,
    sign_in_command: null,
    update_command: null,
    manual_hint: null,
    compatibility: null,
    instance_of: null,
    ...overrides,
  } as EngineStatus;
}

function makeStore(instances: InstanceStore["instances"] = []): InstanceStore {
  return {
    raw: [],
    instances,
    disabled: false,
    error: null,
    conflict: false,
    save: vi.fn().mockResolvedValue(null),
    reload: vi.fn(),
  };
}

describe("CursorCard", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    Object.defineProperty(document, "hidden", { value: false, configurable: true });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("starts browser sign-in, polls while visible, and stops once logged in", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    getCursorAuthStatus
      .mockResolvedValueOnce({ status: "logged_out", source: "none" } satisfies CursorAuthStatus)
      .mockResolvedValueOnce({ status: "pending", source: "browser", login_url: "https://cursor.com/login?code=abc" } satisfies CursorAuthStatus)
      .mockResolvedValueOnce({ status: "logged_in", source: "browser", email: "dev@orbyn.ai" } satisfies CursorAuthStatus);
    startCursorBrowserLogin.mockResolvedValueOnce({
      status: "pending",
      login_url: "https://cursor.com/login?code=abc",
    });

    render(<CursorCard engine={makeEngine()} store={makeStore()} />);

    const signInBtn = await screen.findByRole("button", { name: /Sign in with browser/i });
    fireEvent.click(signInBtn);

    const link = await screen.findByRole("link", { name: /Open sign-in link/i });
    expect(link).toHaveAttribute("href", "https://cursor.com/login?code=abc");
    expect(screen.getByText("Waiting for browser")).toBeInTheDocument();

    // Hidden tab should not trigger a poll tick.
    Object.defineProperty(document, "hidden", { value: true, configurable: true });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2200);
    });
    expect(getCursorAuthStatus).toHaveBeenCalledTimes(1);

    // Visible tab polls and completes login.
    Object.defineProperty(document, "hidden", { value: false, configurable: true });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2200);
    });
    expect(getCursorAuthStatus).toHaveBeenCalledTimes(2);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(2200);
    });
    expect(await screen.findByText(/Signed in as dev@orbyn\.ai via browser\./i)).toBeInTheDocument();
    expect(refreshEngines).toHaveBeenCalled();

    // Further timer ticks do not poll after logged_in.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(getCursorAuthStatus).toHaveBeenCalledTimes(3);
  });

  it("cancels an in-progress browser sign-in flow", async () => {
    getCursorAuthStatus
      .mockResolvedValueOnce({ status: "pending", source: "browser", login_url: "https://cursor.com/login?code=xyz" } satisfies CursorAuthStatus)
      .mockResolvedValueOnce({ status: "logged_out", source: "none" } satisfies CursorAuthStatus);
    cancelCursorAuth.mockResolvedValueOnce({ cancelled: true });

    render(<CursorCard engine={makeEngine()} store={makeStore()} />);

    const cancelBtn = await screen.findByRole("button", { name: /Cancel/i });
    fireEvent.click(cancelBtn);

    await waitFor(() => expect(cancelCursorAuth).toHaveBeenCalledWith(undefined));
    expect(await screen.findByText(/Browser sign-in cancelled\./i)).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: /Sign in with browser/i })).toBeInTheDocument();
  });

  it("signs out and reports how many running threads were stopped", async () => {
    getCursorAuthStatus.mockResolvedValueOnce({
      status: "logged_in",
      source: "browser",
      email: "dev@orbyn.ai",
    } satisfies CursorAuthStatus);
    logoutCursorAuth.mockResolvedValueOnce({
      status: "logged_out",
      cleared: true,
      stopped: 2,
    });

    render(<CursorCard engine={makeEngine({ auth: "logged_in" })} store={makeStore()} />);

    const signOutBtn = await screen.findByRole("button", { name: /Sign out/i });
    fireEvent.click(signOutBtn);

    await waitFor(() => expect(logoutCursorAuth).toHaveBeenCalledWith(undefined));
    expect(await screen.findByText(/Signed out\. Stopped 2 running threads for this account\./i)).toBeInTheDocument();
    expect(refreshEngines).toHaveBeenCalled();
  });

  it("shows CURSOR_API_KEY env override state and hides browser sign-in", async () => {
    getCursorAuthStatus.mockResolvedValueOnce({
      status: "api_key",
      source: "env",
    } satisfies CursorAuthStatus);

    render(<CursorCard engine={makeEngine({ auth: "logged_in" })} store={makeStore()} />);

    expect(await screen.findByText("CURSOR_API_KEY")).toBeInTheDocument();
    expect(screen.getByText(/Browser sign-in is bypassed while this variable is set\./i)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Sign in with browser/i })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Sign out/i })).not.toBeInTheDocument();
  });

  it("switches between configured Cursor instances and queries each instance_id", async () => {
    getCursorAuthStatus
      .mockResolvedValueOnce({ status: "logged_in", source: "browser", email: "personal@orbyn.ai" } satisfies CursorAuthStatus)
      .mockResolvedValueOnce({ status: "logged_out", source: "none", instance_id: "cursor-work" } satisfies CursorAuthStatus);

    const store = makeStore([
      { id: "cursor-work", driver: "cursor", name: "Work account", enabled: true },
    ]);

    render(<CursorCard engine={makeEngine({ auth: "logged_in" })} store={store} />);

    expect(await screen.findByText(/personal@orbyn\.ai/i)).toBeInTheDocument();

    const trigger = screen.getByRole("button", { name: /Grok Build \(Cursor\) account/i });
    fireEvent.click(trigger);
    const workOption = await screen.findByRole("option", { name: /Work account/i });
    fireEvent.click(workOption);

    await waitFor(() => expect(getCursorAuthStatus).toHaveBeenLastCalledWith("cursor-work", expect.any(AbortSignal)));
    expect(await screen.findByText(/Not signed in\./i)).toBeInTheDocument();
  });

  it("aborts in-flight polls and ignores stale responses when switching instances", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let resolveStalePoll: ((value: CursorAuthStatus) => void) | null = null;
    let pollSignal: AbortSignal | undefined;

    getCursorAuthStatus.mockImplementation((instanceId?: string, signal?: AbortSignal) => {
      if (instanceId === undefined) {
        // First load is pending; second call (from poll) stays in flight until switched.
        if (!resolveStalePoll && getCursorAuthStatus.mock.calls.filter(([id]) => id === undefined).length === 1) {
          return Promise.resolve({
            status: "pending",
            source: "browser",
            login_url: "https://cursor.com/login?code=personal",
          } satisfies CursorAuthStatus);
        }
        pollSignal = signal;
        return new Promise<CursorAuthStatus>((resolve) => {
          resolveStalePoll = resolve;
        });
      }
      return Promise.resolve({
        status: "logged_out",
        source: "none",
        instance_id: "cursor-work",
      } satisfies CursorAuthStatus);
    });

    const store = makeStore([
      { id: "cursor-work", driver: "cursor", name: "Work account", enabled: true },
    ]);

    render(<CursorCard engine={makeEngine()} store={store} />);

    expect(await screen.findByText("Waiting for browser")).toBeInTheDocument();

    // Advance timer to start a poll for the default instance.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2100);
    });
    expect(resolveStalePoll).not.toBeNull();
    expect(pollSignal?.aborted).toBe(false);

    // Switch to Work account while the default instance poll is still in flight.
    const trigger = screen.getByRole("button", { name: /Grok Build \(Cursor\) account/i });
    fireEvent.click(trigger);
    const workOption = await screen.findByRole("option", { name: /Work account/i });
    fireEvent.click(workOption);

    // In-flight poll is aborted immediately on switch.
    expect(pollSignal?.aborted).toBe(true);
    expect(await screen.findByText(/Not signed in\./i)).toBeInTheDocument();

    // Even if the stale poll promise later resolves with logged_in, it must not overwrite Work account.
    await act(async () => {
      resolveStalePoll?.({ status: "logged_in", source: "browser", email: "stale@orbyn.ai" });
      await Promise.resolve();
    });
    expect(screen.queryByText(/stale@orbyn\.ai/i)).not.toBeInTheDocument();
    expect(screen.getByText(/Not signed in\./i)).toBeInTheDocument();
  });
});
