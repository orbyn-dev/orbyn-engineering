import { render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { installMockFetch } from "../../test-support";
import { SnapshotRuntime } from "../snapshot";
import { resetSnapshotRuntimeForTests, useSnapshot } from "../snapshot/runtime";
import { installSnapshotTransport } from "../snapshot/shell";
import { PluginsPage } from "./PluginsPage";
import { resetPluginsStore } from "./state/pluginsStore";

afterEach(() => {
  resetPluginsStore();
  resetSnapshotRuntimeForTests();
  installSnapshotTransport(null);
  vi.restoreAllMocks();
});

it("explains Windows capture support without asking desktop users to open the desktop app", async () => {
  installMockFetch();
  const invoke = vi.fn(async () => ({
    platform: "windows", supported: false, enabled: false, shortcut_registered: false,
    shortcut_message: null, permissions: { screen_recording: false, accessibility: false },
    needs_setup: null, message: null,
  }));
  installSnapshotTransport({ invoke, listen: async () => () => undefined });
  render(<><SnapshotRuntime /><PluginsPage plugin="snap_shot" /></>);

  expect(await screen.findByRole("heading", { name: /capture is unavailable on Windows/i })).toBeVisible();
  expect(screen.queryByText(/desktop app/i)).toBeNull();
  expect(screen.getByRole("switch", { name: "Enable Point and Chat" })).toBeDisabled();
  expect(useSnapshot.getState().client).toBeNull();
  expect(invoke).toHaveBeenCalledExactlyOnceWith("snapshot_state");
});
