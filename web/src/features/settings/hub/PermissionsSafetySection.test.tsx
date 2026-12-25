import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { installMockFetch } from "../../../test-support";
import { resetComputerControlStore, setComputerSafetyHelperOwned } from "../../computer";
import { resetPluginsStore, usePluginsStore } from "../../plugins";
import { PermissionsSafetySection } from "./PermissionsSafetySection";

function clearTauriBridge() {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
}

describe("PermissionsSafetySection", () => {
  let mock: MockApi;

  beforeEach(() => {
    clearTauriBridge();
    setComputerSafetyHelperOwned(false);
    resetPluginsStore();
    resetComputerControlStore();
    mock = installMockFetch();
  });

  afterEach(() => {
    clearTauriBridge();
    setComputerSafetyHelperOwned(false);
    resetPluginsStore();
    resetComputerControlStore();
    vi.restoreAllMocks();
  });

  it("exposes #general-screen-recording anchor and wires canonical Computer Use safety toggles with desktop sync", async () => {
    const invoke = vi.fn(async (command: string) => {
      if (command === "computer_permissions_status") {
        return {
          platform: "macos",
          accessibility: false,
          screen_recording: true,
          microphone: true,
          all_granted: false,
          polling: false,
          panes: [],
        };
      }
      if (command === "computer_use_tcc_status") {
        return {
          supported: true,
          accessibility: false,
          screen_recording: true,
          all_granted: false,
          open: false,
        };
      }
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };

    const user = userEvent.setup();
    const { container } = render(<PermissionsSafetySection />);

    const screenRecRow = container.querySelector("#general-screen-recording");
    expect(screenRecRow).not.toBeNull();
    expect(screenRecRow).toHaveTextContent("Screen Recording");
    expect(await screen.findByText("Granted")).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().permissions).not.toBeNull());

    const pointerSwitch = await screen.findByRole("switch", { name: "Auto-pause on pointer movement" });
    const escSwitch = screen.getByRole("switch", { name: "Double-Esc panic abort" });
    expect(pointerSwitch).toBeChecked();
    expect(escSwitch).toBeChecked();

    await user.click(pointerSwitch);
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.computer_use.pointer_pause).toBe(false),
    );
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("computer_safety_configure", {
        pointerPause: false,
        doubleEscAbort: true,
      }),
    );

    await user.click(escSwitch);
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.computer_use.double_esc_abort).toBe(false),
    );
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("computer_safety_configure", {
        pointerPause: false,
        doubleEscAbort: false,
      }),
    );
  });

  it("skips Tauri computer_safety_configure before permissions resolve and when helper owns safety", async () => {
    let resolveDaemonPerms!: (value: Response) => void;
    const realFetch = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation((input, init) => {
      if (String(input) === "/api/computer/permissions" && (!init?.method || init.method === "GET")) {
        return new Promise<Response>((resolve) => { resolveDaemonPerms = resolve; });
      }
      return realFetch(input, init);
    });
    const invoke = vi.fn(async () => null);
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };

    const user = userEvent.setup();
    render(<PermissionsSafetySection />);
    const pointerSwitch = await screen.findByRole("switch", { name: "Auto-pause on pointer movement" });
    expect(usePluginsStore.getState().permissions).toBeNull();

    // Toggling before permissions resolve must persist config without spuriously arming Tauri safety.
    await user.click(pointerSwitch);
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.computer_use.pointer_pause).toBe(false),
    );
    expect(invoke).not.toHaveBeenCalledWith("computer_safety_configure", expect.anything());

    // Once daemon resolves helper_installed=true, helper owns safety and Tauri configure stays skipped.
    resolveDaemonPerms(
      new Response(
        JSON.stringify({
          platform: "macos",
          accessibility: true,
          screen_recording: true,
          microphone: true,
          helper_installed: true,
          helper_running: true,
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      ),
    );
    await waitFor(() => expect(usePluginsStore.getState().permissions?.helper_installed).toBe(true));

    const escSwitch = screen.getByRole("switch", { name: "Double-Esc panic abort" });
    await user.click(escSwitch);
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.computer_use.double_esc_abort).toBe(false),
    );
    expect(invoke).not.toHaveBeenCalledWith("computer_safety_configure", expect.anything());
  });

  it("disables safety switches while saving to prevent stale rapid double-toggles and surfaces save errors inline", async () => {
    const user = userEvent.setup();
    render(<PermissionsSafetySection />);
    const pointerSwitch = await screen.findByRole("switch", { name: "Auto-pause on pointer movement" });
    const escSwitch = screen.getByRole("switch", { name: "Double-Esc panic abort" });

    let resolveSave!: (value: Response) => void;
    const realFetch = vi.mocked(fetch).getMockImplementation()!;
    let putCount = 0;
    vi.mocked(fetch).mockImplementation((input, init) => {
      if (String(input) === "/api/computer/config" && init?.method === "PUT") {
        putCount += 1;
        return new Promise<Response>((resolve) => { resolveSave = resolve; });
      }
      return realFetch(input, init);
    });

    await user.click(pointerSwitch);
    await waitFor(() => {
      expect(pointerSwitch).toBeDisabled();
      expect(escSwitch).toBeDisabled();
    });
    await user.click(escSwitch);
    expect(putCount).toBe(1);

    resolveSave(
      new Response(
        JSON.stringify({ enabled: false, mode: "off", pointer_pause: false, double_esc_abort: true }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      ),
    );
    await waitFor(() => expect(pointerSwitch).toBeEnabled());
    expect(usePluginsStore.getState().overview?.computer_use).toMatchObject({
      pointer_pause: false,
      double_esc_abort: true,
    });

    // Save error renders an inline alert banner inside Computer Use & macOS permissions.
    vi.mocked(fetch).mockImplementation(realFetch);
    mock.fail("/api/computer/config", 1, 500, "internal", "Could not save safety settings.", "PUT");
    await user.click(escSwitch);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not save safety settings.");
    expect(usePluginsStore.getState().overview?.computer_use.double_esc_abort).toBe(true);
  });

  it("avoids duplicate Protected apps blocklist heading and mutes subordinate Computer Use toggles when off", async () => {
    const { container } = render(<PermissionsSafetySection />);
    const pointerSwitch = await screen.findByRole("switch", { name: "Auto-pause on pointer movement" });
    const escSwitch = screen.getByRole("switch", { name: "Double-Esc panic abort" });

    expect(pointerSwitch.closest(".setting-line")).toHaveAttribute("data-muted", "true");
    expect(pointerSwitch.closest(".setting-line")).toHaveAttribute("data-subordinate", "true");
    expect(escSwitch.closest(".setting-line")).toHaveAttribute("data-muted", "true");
    expect(escSwitch.closest(".setting-line")).toHaveAttribute("data-subordinate", "true");

    const headings = [...container.querySelectorAll("h2")].map((el) => el.textContent?.trim());
    expect(headings).not.toContain("Protected apps blocklist");
    expect(container.querySelector("#safety-protected-apps")).toHaveTextContent("Protected apps blocklist");
  });
});
