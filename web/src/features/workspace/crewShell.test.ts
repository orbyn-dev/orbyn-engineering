import { act, cleanup, render, renderHook, screen } from "@testing-library/react";
import { createElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../api/types";
import * as realCrewShell from "../crew/shell";
import {
  installCrewShell,
  useCloseLeadPendingSafe,
  useCrewProfilesSafe,
} from "./crewShell";
import { useSyncFocusedBot } from "./sidebar/threadBots";

const makeThread = (id: string): Thread => ({
  id,
  project_id: "p1",
  title: "Test thread",
  engine: "claude",
  model: null,
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  scratch: false,
  lifecycle: {
    pinned_at: null,
    archived_at: null,
    settled_at: null,
    snoozed_until: null,
    unread: false,
    auto_settle: null,
    position: 0,
    parent_thread_id: null,
    relation: null,
    permission_mode: "supervised",
  },
});

afterEach(() => {
  cleanup();
  act(() => {
    realCrewShell.useCloseLead.getState().setPending(null);
    realCrewShell.useBotSessionFocus.getState().clear();
    realCrewShell.useCrewProfiles.setState({
      global: { ...realCrewShell.useCrewProfiles.getState().global, defaultFaceStyle: "mochi" },
      projects: {},
    });
    installCrewShell(null);
  });
});

describe("crewShell cold-boot null -> installed transitions", () => {
  it("keeps useCloseLeadPendingSafe subscribed across Object.is-equal install", () => {
    installCrewShell(null);
    realCrewShell.useCloseLead.getState().setPending(null);

    const renderCount = vi.fn();
    function Probe() {
      const pending = useCloseLeadPendingSafe();
      renderCount();
      return createElement("span", { "data-testid": "pending" }, String(pending));
    }

    render(createElement(Probe));
    expect(screen.getByTestId("pending")).toHaveTextContent("false");

    act(() => {
      installCrewShell(realCrewShell);
    });
    expect(screen.getByTestId("pending")).toHaveTextContent("false");

    act(() => {
      realCrewShell.useCloseLead.getState().setPending({
        thread: makeThread("t1"),
        verb: "settle",
        tasks: [],
        done: () => undefined,
      });
    });
    expect(screen.getByTestId("pending")).toHaveTextContent("true");

    act(() => {
      realCrewShell.useCloseLead.getState().setPending(null);
    });
    expect(screen.getByTestId("pending")).toHaveTextContent("false");
    expect(renderCount.mock.calls.length).toBeLessThan(10);
  });

  it("keeps useCrewProfilesSafe subscribed across Object.is-equal install", () => {
    installCrewShell(null);
    realCrewShell.useCrewProfiles.setState({
      global: { ...realCrewShell.useCrewProfiles.getState().global, defaultFaceStyle: "mochi" },
      projects: {},
    });

    const { result } = renderHook(() =>
      useCrewProfilesSafe((state) => state.global.defaultFaceStyle),
    );
    expect(result.current).toBe("mochi");

    act(() => {
      installCrewShell(realCrewShell);
    });
    expect(result.current).toBe("mochi");

    act(() => {
      realCrewShell.useCrewProfiles.setState({
        global: { ...realCrewShell.useCrewProfiles.getState().global, defaultFaceStyle: "ahoge" },
        projects: {},
      });
    });
    expect(result.current).toBe("ahoge");
  });

  it("re-binds useSyncFocusedBot to the real focus store across Object.is-equal install", () => {
    installCrewShell(null);
    realCrewShell.useBotSessionFocus.getState().clear();

    const t1 = makeThread("t1");
    const initialThreads: Record<string, Thread> = { t1 };
    const { rerender } = renderHook(
      ({ threads }: { threads: Record<string, Thread> }) => useSyncFocusedBot(threads, true),
      { initialProps: { threads: initialThreads } },
    );

    act(() => {
      installCrewShell(realCrewShell);
    });

    act(() => {
      realCrewShell.useBotSessionFocus.getState().focus({
        id: "bot-1",
        threadId: "t1",
        role: "builder",
      });
    });
    expect(realCrewShell.useBotSessionFocus.getState().focused?.threadId).toBe("t1");

    rerender({ threads: {} });
    expect(realCrewShell.useBotSessionFocus.getState().focused).toBeNull();
  });
});
