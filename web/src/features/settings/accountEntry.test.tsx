import { render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../mock/api";
import { parseRoute } from "../../product/state/route";
import { installMockFetch } from "../../test-support";
import { SettingsPage } from "./SettingsPage";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
});

describe("Account & Sync inside consolidated Settings", () => {
  it("keeps Account & Sync out of the top-level 7-tab sidebar and hides the Account block when gate is off", async () => {
    render(<SettingsPage section={null} onClose={() => undefined} />);
    const general = await screen.findByRole("link", { name: "General" });
    expect(general).toBeVisible();
    expect(general).toHaveAttribute("aria-current", "page");
    expect(screen.queryByRole("link", { name: "Account & Sync" })).toBeNull();
    expect(screen.queryByText("Applies to this computer")).toBeNull();
    expect(await screen.findByText("Quit confirmation")).toBeVisible();
    expect(screen.getByText("Thread notifications")).toBeVisible();
    expect(screen.getByText("In-app toasts", { selector: ".setting-line-title" })).toBeVisible();
  });

  it("aliases legacy #/settings/account to System & Shortcuts and renders Account & Sync when gate is on", async () => {
    expect(parseRoute("#/settings/account")).toEqual({ name: "settings", section: "maintenance" });
    mock.reset("account");
    render(<SettingsPage section="maintenance" onClose={() => undefined} />);
    await waitFor(() => expect(screen.getByRole("heading", { name: "Account & sync" })).toBeVisible());
  });
});
