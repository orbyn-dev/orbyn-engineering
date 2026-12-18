import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SemStatus } from "../../../generated/SemStatus";
import { resetPluginsStore, usePluginsStore } from "../../plugins";
import * as settingsApi from "../api";
import { SemStatusCard } from "./SemStatusCard";

afterEach(() => {
  resetPluginsStore();
  vi.restoreAllMocks();
});

const BUNDLED_STATUS: SemStatus = {
  available: true,
  version: "0.30.1",
  source: "bundled",
  local_only: true,
  pinned_version: "0.30.1",
  pinned_commit: "9f4a8b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a",
  reason: null,
};

const UNAVAILABLE_STATUS: SemStatus = {
  available: false,
  version: null,
  source: "unavailable",
  local_only: true,
  pinned_version: "0.30.1",
  pinned_commit: "9f4a8b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a",
  reason: "sem helper binary is not bundled in local dev builds.",
};

describe("SemStatusCard", () => {
  it("renders bundled available status with version, source badge, offline pill, and pinned commit", async () => {
    const spy = vi.spyOn(settingsApi, "semStatus").mockResolvedValue(BUNDLED_STATUS);

    render(<SemStatusCard />);

    const region = screen.getByRole("region", { name: "Semantic VCS (sem) local status" });
    expect(region).toBeVisible();
    expect(screen.getByText("Semantic VCS (sem)")).toBeVisible();
    expect(screen.getByText("100% local · Offline")).toBeVisible();

    expect(await screen.findByText("v0.30.1 · Bundled helper")).toBeVisible();
    expect(screen.getByText("Pinned v0.30.1 (9f4a8b1)")).toBeVisible();
    expect(screen.getByText("32 languages · zero cloud client")).toBeVisible();
    expect(screen.getByRole("button", { name: "Verify" })).toBeEnabled();
    expect(spy).toHaveBeenCalledTimes(1);
  });

  it("renders unavailable status with calm muted pill and reason copy", async () => {
    vi.spyOn(settingsApi, "semStatus").mockResolvedValue(UNAVAILABLE_STATUS);

    render(<SemStatusCard />);

    expect(await screen.findByText("Not bundled in dev")).toBeVisible();
    expect(screen.getByText("sem helper binary is not bundled in local dev builds.")).toBeVisible();
    expect(screen.getByText("Pinned v0.30.1 (9f4a8b1)")).toBeVisible();
  });

  it("re-calls semStatus when Verify is clicked and updates rendered status", async () => {
    const user = userEvent.setup();
    const spy = vi
      .spyOn(settingsApi, "semStatus")
      .mockResolvedValueOnce(UNAVAILABLE_STATUS)
      .mockResolvedValueOnce({
        ...BUNDLED_STATUS,
        version: "0.31.0",
        source: "env_override",
        pinned_version: "0.31.0",
        pinned_commit: "abcdef1234567890",
      });

    render(<SemStatusCard />);

    expect(await screen.findByText("Not bundled in dev")).toBeVisible();
    expect(spy).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole("button", { name: "Verify" }));

    expect(await screen.findByText("v0.31.0 · Env override")).toBeVisible();
    expect(screen.getByText("Pinned v0.31.0 (abcdef1)")).toBeVisible();
    expect(spy).toHaveBeenCalledTimes(2);
  });

  it("falls back gracefully without throwing when semStatus rejects", async () => {
    vi.spyOn(settingsApi, "semStatus").mockRejectedValue(new Error("network down"));

    render(<SemStatusCard />);

    expect(await screen.findByText("Not bundled in dev")).toBeVisible();
    expect(screen.getByText("Could not check local sem status")).toBeVisible();
    await waitFor(() => expect(screen.getByRole("button", { name: "Verify" })).toBeEnabled());
  });

  it("renders identical DOM and does not fetch /api/plugins with or without Kernel catalog metadata", async () => {
    const user = userEvent.setup();
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const spy = vi.spyOn(settingsApi, "semStatus").mockResolvedValue(BUNDLED_STATUS);

    const withoutOverview = render(<SemStatusCard />);
    expect(await screen.findByText("v0.30.1 · Bundled helper")).toBeVisible();
    const htmlWithoutOverview = screen.getByRole("region", {
      name: "Semantic VCS (sem) local status",
    }).outerHTML;
    expect(fetchSpy).not.toHaveBeenCalled();
    withoutOverview.unmount();

    usePluginsStore.setState({
      overview: {
        plugins: [
          {
            id: "sem",
            name: "Semantic Code (sem)",
            description: "Structural code entity search, semantic diffs, and impact analysis.",
            group: "builtin",
            beta: false,
            enabled: true,
            always_enableable: true,
            configurable: true,
            source: "builtin",
            status_badge: "Built-in",
            settings_route: "#/plugins/sem",
            kernel_plugin_id: "orbyn.vcs.sem",
            client_view: "sem.overview",
            availability: "ready",
          },
        ],
        computer_use: {
          enabled: false,
          mode: "off",
          pointer_pause: true,
          double_esc_abort: true,
        },
        voice: {
          enabled: true,
          engine: "builtin_sherpa",
          hotkey: "Option+Space",
          floating_pill: true,
          tts_replies: false,
          include_active_window_default: false,
        },
      },
    });

    render(<SemStatusCard />);
    expect(await screen.findByText("v0.30.1 · Bundled helper")).toBeVisible();
    const htmlWithKernel = screen.getByRole("region", {
      name: "Semantic VCS (sem) local status",
    }).outerHTML;
    expect(htmlWithKernel).toBe(htmlWithoutOverview);
    expect(fetchSpy).not.toHaveBeenCalled();

    const callsBeforeVerify = spy.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Verify" }));
    await waitFor(() => expect(spy.mock.calls.length).toBe(callsBeforeVerify + 1));
  });
});
