import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { installMockFetch } from "../../test-support";
import { SnapshotRuntime } from "../snapshot";
import { resetSnapshotRuntimeForTests, useSnapshot } from "../snapshot/runtime";
import { installSnapshotTransport } from "../snapshot/shell";
import { PluginsPage } from "./PluginsPage";
import { resetPluginsStore, usePluginsStore } from "./state/pluginsStore";

beforeEach(() => {
  resetPluginsStore();
  resetSnapshotRuntimeForTests();
  installMockFetch();
});

afterEach(() => {
  resetPluginsStore();
  resetSnapshotRuntimeForTests();
  installSnapshotTransport(null);
  vi.restoreAllMocks();
});

it.each([undefined, "snap_shot"])("blocks Point and Chat toggles until Windows reports support (plugin %s)", async (plugin) => {
  let reply!: () => void;
  const pending = new Promise<void>((resolve) => { reply = resolve; });
  const invoke = vi.fn(async () => {
    await pending;
    return {
      platform: "windows", supported: false, enabled: false, shortcut_registered: false,
      shortcut_message: null, permissions: { screen_recording: false, accessibility: false },
      needs_setup: null, message: null,
    };
  });
  installSnapshotTransport({ invoke, listen: async () => () => undefined });
  render(<><SnapshotRuntime /><PluginsPage plugin={plugin} /></>);
  await waitFor(() => {
    expect(usePluginsStore.getState().loading).toBe(false);
    expect(usePluginsStore.getState().overview).not.toBeNull();
  });
  const toggle = () => screen.getByRole("switch", { name: "Enable Point and Chat" });
  expect(invoke).toHaveBeenCalledWith("snapshot_state");
  expect(toggle()).toBeDisabled();
  await act(async () => {
    reply();
    await useSnapshot.getState().start();
  });
  expect(useSnapshot.getState().status).toBe("hidden");
  expect(toggle()).toBeDisabled();
  expect(toggle()).not.toBeChecked();
  expect(invoke).toHaveBeenCalledTimes(1);
});
