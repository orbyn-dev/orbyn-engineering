import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { useComputerControlStore } from "../../computer";
import { resetPluginsStore, usePluginsStore } from "../../plugins";
import { PermissionsSafetySection } from "./PermissionsSafetySection";

function clearTauriBridge() {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
}

describe("PermissionsSafetySection", () => {
  beforeEach(() => {
    clearTauriBridge();
    resetPluginsStore();
    useComputerControlStore.getState().reset();
    installMockFetch();
  });

  afterEach(() => {
    clearTauriBridge();
    resetPluginsStore();
    useComputerControlStore.getState().reset();
    useUi.setState({ snapshotExcludedApps: [] });
    vi.restoreAllMocks();
  });

  it("exposes #general-screen-recording anchor and delegates Computer Use safety toggles to Plugins › Computer Use", async () => {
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

    const { container } = render(<PermissionsSafetySection />);

    const screenRecRow = container.querySelector("#general-screen-recording");
    expect(screenRecRow).not.toBeNull();
    expect(screenRecRow).toHaveTextContent("Screen Recording");
    expect(await screen.findByText("Granted")).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().permissions).not.toBeNull());

    expect(screen.getByRole("link", { name: "Configure" })).toHaveAttribute("href", "#/plugins/computer_use");
    expect(screen.queryByRole("switch", { name: "Auto-pause on pointer movement" })).toBeNull();
    expect(screen.queryByRole("switch", { name: "Double-Esc panic abort" })).toBeNull();
  });

  it("avoids duplicate Protected apps blocklist heading and omits duplicate Computer Use safety toggles", async () => {
    const { container } = render(<PermissionsSafetySection />);
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    expect(screen.queryByRole("switch", { name: "Auto-pause on pointer movement" })).toBeNull();
    expect(screen.queryByRole("switch", { name: "Double-Esc panic abort" })).toBeNull();

    const headings = [...container.querySelectorAll("h2")].map((el) => el.textContent?.trim());
    expect(headings).not.toContain("Protected apps blocklist");
    expect(container.querySelector("#safety-protected-apps")).toHaveTextContent("Protected apps blocklist");
  });

  it("relocates focus when removing protected apps instead of dropping to body", async () => {
    const user = userEvent.setup();
    useUi.setState({ snapshotExcludedApps: ["1Password", "Keychain"] });
    render(<PermissionsSafetySection />);
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    await user.click(screen.getByRole("button", { name: "Remove protected app 1Password" }));
    expect(screen.getByRole("button", { name: "Remove protected app Keychain" })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Remove protected app Keychain" }));
    expect(screen.getByRole("textbox", { name: "Add protected app" })).toHaveFocus();
  });

  it("UX-151: places the full bundle ID example in wrapping aria-describedby helper text and keeps stored identifiers intact", async () => {
    const user = userEvent.setup();
    render(<PermissionsSafetySection />);
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    const input = screen.getByRole("textbox", { name: "Add protected app" });
    expect(input).toHaveAttribute("placeholder", "e.g. 1Password");
    const hintId = input.getAttribute("aria-describedby");
    expect(hintId).toBeTruthy();
    const hint = document.getElementById(hintId!);
    expect(hint).not.toBeNull();
    expect(hint).toHaveTextContent("com.agilebits.onepassword7");

    await user.type(input, "com.agilebits.onepassword7");
    await user.click(screen.getByRole("button", { name: "Add app" }));
    expect(useUi.getState().snapshotExcludedApps).toEqual(["com.agilebits.onepassword7"]);
  });
});
