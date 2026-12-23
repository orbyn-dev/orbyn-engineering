import { render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../mock/api";
import { installMockFetch } from "../../test-support";
import { SettingsPage } from "./SettingsPage";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
});

describe("the Account category in Settings", () => {
  it("settings-account-gate-off: hides Account from the Settings list while accounts are off and shows General with no disabled item", async () => {
    render(<SettingsPage section={null} onClose={() => undefined} />);
    const general = await screen.findByRole("link", { name: "General" });
    expect(general).toBeVisible();
    expect(general).toHaveAttribute("aria-current", "page");
    expect(screen.queryByRole("link", { name: "Account & Sync" })).toBeNull();
    expect(screen.queryByText("Account & Sync")).toBeNull();
    expect(screen.queryByText("Applies to this computer")).toBeNull();
    expect(await screen.findByText("Quit confirmation")).toBeVisible();
    expect(screen.getByText("New threads start in")).toBeVisible();
    expect(screen.getByText("Thread notifications")).toBeVisible();
    expect(screen.getByText("In-app toasts", { selector: ".setting-line-title" })).toBeVisible();
    expect(screen.queryByText("Open at launch")).toBeNull();
    expect(screen.queryByText("Send anonymous crash reports")).toBeNull();
  });

  it("goes to General when the address names Account and the gate is off", async () => {
    render(<SettingsPage section="account" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
  });

  it("opens Account from its group while the gate is on without outbound eject links or Labs", async () => {
    mock.reset("account");
    render(<SettingsPage section={null} onClose={() => undefined} />);
    await waitFor(() => expect(screen.getByRole("link", { name: "Account & Sync" })).toHaveAttribute("href", "#/settings/account"));
    const group = screen.getByRole("group", { name: "Privacy & System" });
    expect(within(group).getAllByRole("link").map((link) => link.textContent)).toEqual([
      "Privacy & Redaction",
      "Account & Sync",
      "Maintenance",
      "About",
    ]);
  });
});
