import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppConsentGrant } from "../../../api/types";
import { installMockFetch, withTauriBridge as clearTauriBridge } from "../../../test-support";
import { api } from "../api";
import { PluginsPage } from "../PluginsPage";
import { resetPluginsStore } from "../state/pluginsStore";

describe("ComputerUsePage focus restoration", () => {
  beforeEach(() => { clearTauriBridge(); resetPluginsStore(); installMockFetch(); });
  afterEach(() => { clearTauriBridge(); resetPluginsStore(); vi.restoreAllMocks(); });

  it("moves focus to next row or section heading after Revoke and Allow", async () => {
    const user = userEvent.setup();
    let currentGrants: AppConsentGrant[] = [
      { app_id: "safari", bundle_or_aumid: "com.apple.Safari", display_name: "Safari", decision: "always_allow", updated_at: "2026-12-24T00:00:00Z" },
      { app_id: "notes", bundle_or_aumid: "com.apple.Notes", display_name: "Notes", decision: "always_allow", updated_at: "2026-12-24T00:00:00Z" },
    ];
    vi.spyOn(api, "listComputerGrants").mockImplementation(async () => [...currentGrants]);
    vi.spyOn(api, "listComputerApps").mockResolvedValue([
      { id: "figma", name: "Figma", bundle_id: "com.figma.Desktop", pid: 101, is_active: false },
      { id: "slack", name: "Slack", bundle_id: "com.tinyspeck.slackmacgap", pid: 102, is_active: false },
    ]);
    vi.spyOn(api, "deleteComputerGrant").mockImplementation(async (appId) => {
      currentGrants = currentGrants.filter((g) => g.app_id !== appId);
      return { deleted: true };
    });
    vi.spyOn(api, "upsertComputerGrant").mockImplementation(async (req) => {
      const saved: AppConsentGrant = { ...req, updated_at: "2026-12-24T00:01:00Z" };
      currentGrants = [...currentGrants.filter((g) => g.app_id !== req.app_id), saved];
      return saved;
    });

    render(<PluginsPage plugin="computer_use" />);
    const consent = await screen.findByRole("region", { name: "Per-app consent" });
    await user.click(await within(consent).findByRole("button", { name: "Revoke Safari" }));
    await waitFor(() => expect(within(consent).queryByRole("button", { name: "Revoke Safari" })).toBeNull());
    expect(within(consent).getByRole("button", { name: "Revoke Notes" })).toHaveFocus();

    await user.click(within(consent).getByRole("button", { name: "Revoke Notes" }));
    await waitFor(() => expect(within(consent).queryByRole("button", { name: "Revoke Notes" })).toBeNull());
    expect(within(consent).getByRole("heading", { name: "Per-app consent" })).toHaveFocus();

    await user.click(within(consent).getByRole("button", { name: "Allow Figma" }));
    await waitFor(() => expect(within(consent).queryByRole("button", { name: "Allow Figma" })).toBeNull());
    expect(within(consent).getByRole("button", { name: "Allow Slack" })).toHaveFocus();

    await user.click(within(consent).getByRole("button", { name: "Allow Slack" }));
    await waitFor(() => expect(within(consent).queryByRole("button", { name: "Allow Slack" })).toBeNull());
    expect(within(consent).getByRole("heading", { name: "Running apps" })).toHaveFocus();

    // Moving focus to a sibling input inside the same section during async Revoke is not stolen.
    const delQueue: Array<() => void> = [];
    vi.spyOn(api, "deleteComputerGrant").mockImplementationOnce(() => new Promise((r) => { delQueue.push(() => { currentGrants = currentGrants.filter((g) => g.app_id !== "figma"); r({ deleted: true }); }); }));
    await user.click(within(consent).getByRole("button", { name: "Revoke Figma" }));
    const appIdInput = within(consent).getByLabelText("App ID");
    appIdInput.focus();
    delQueue.shift()?.();
    await waitFor(() => expect(within(consent).queryByRole("button", { name: "Revoke Figma" })).toBeNull());
    expect(appIdInput).toHaveFocus();
  });
});
