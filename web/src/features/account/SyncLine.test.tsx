import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import { installMockFetch } from "../../test-support";
import { accountApi } from "./api";
import { clearConnectRequest, requestConnect, takeConnectRequest } from "./changes";
import { AccountSection } from "./AccountSection";
import { ConnectChoice } from "./ConnectDialogs";
import { SyncTitleButton, useSignedInAccount } from "./SyncLine";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
});
afterEach(() => {
  vi.restoreAllMocks();
});

function Narrow() {
  const account = useSignedInAccount();
  return account ? <SyncTitleButton view={account.view} reload={account.reload} /> : <span>no status</span>;
}

describe("the sync popover on a computer whose settings are not connected", () => {
  it("says so neutrally and Connect settings opens the connect dialog on the Account page", async () => {
    mock.reset("account");
    mock.setAccount({ connectNeeded: true });
    await fetch("/api/account/sign-in", { method: "POST", body: JSON.stringify({ email: "dev@example.com", password: "correct horse battery" }) });
    await fetch("/api/account/connect/later", { method: "POST" });
    const user = userEvent.setup();
    render(<><Narrow /><AccountSection /></>);
    await user.click(await screen.findByRole("button", { name: "Sync: Not connected" }));
    const popover = await screen.findByRole("dialog", { name: "Sync" });
    expect(popover).toHaveTextContent("Not connected");
    expect(popover).toHaveTextContent("This computer’s settings stay here. Connect them to your account to sync appearance, keybindings and chat and diff preferences.");
    expect(popover).not.toHaveTextContent("waiting");
    expect(within(popover).queryByRole("button", { name: "Sync now" })).toBeNull();
    await user.click(within(popover).getByRole("button", { name: "Connect settings" }));
    expect(await screen.findByRole("dialog", { name: "Sync your settings?" })).toBeVisible();
    expect(screen.queryByRole("dialog", { name: "Sync" })).toBeNull();
  });
});

describe("an ask to connect settings that nobody took", () => {
  it("is dropped when the Account page reads a signed-out account, so it cannot open the dialog later", async () => {
    mock.reset("account");
    requestConnect();
    render(<AccountSection />);
    await screen.findByText("Sign in to sync settings");
    await waitFor(() => expect(takeConnectRequest()).toBe(false));
  });

  it("is taken once, and clearConnectRequest drops it", () => {
    requestConnect();
    expect(takeConnectRequest()).toBe(true);
    expect(takeConnectRequest()).toBe(false);
    requestConnect();
    clearConnectRequest();
    expect(takeConnectRequest()).toBe(false);
  });
});

describe("the sync icon in the title bar", () => {
  it("is not there while the gate is off", async () => {
    render(<Narrow />);
    await waitFor(() => expect(mock.handle("GET", "/api/account").body).toMatchObject({ available: false }));
    expect(await screen.findByText("no status")).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Sync:/ })).toBeNull();
  });

  it("is not there while signed out", async () => {
    mock.reset("account");
    render(<Narrow />);
    expect(await screen.findByText("no status")).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Sync:/ })).toBeNull();
  });

  it("in a narrow window is one button that opens the same popover", async () => {
    mock.reset("account");
    await fetch("/api/account/sign-in", { method: "POST", body: JSON.stringify({ email: "dev@example.com", password: "correct horse battery" }) });
    const user = userEvent.setup();
    render(<Narrow />);
    await user.click(await screen.findByRole("button", { name: "Sync: Synced" }));
    expect(await screen.findByRole("dialog", { name: "Sync" })).toHaveTextContent("Up to date");
  });

  it("surfaces an error and reloads when a sync action fails in the popover", async () => {
    mock.reset("account");
    await fetch("/api/account/sign-in", { method: "POST", body: JSON.stringify({ email: "dev@example.com", password: "correct horse battery" }) });
    const pauseSync = vi.spyOn(accountApi, "pauseSync").mockRejectedValueOnce(new Error("boom"));
    const user = userEvent.setup();
    render(<Narrow />);
    await user.click(await screen.findByRole("button", { name: "Sync: Synced" }));
    const popover = await screen.findByRole("dialog", { name: "Sync" });
    await user.click(within(popover).getByRole("button", { name: "Pause sync" }));
    await waitFor(() => expect(pauseSync).toHaveBeenCalledTimes(1));
    expect(await within(popover).findByText("Couldn’t change sync. Nothing was changed.")).toBeVisible();
  });
});

describe("ConnectChoice", () => {
  it("re-enables dialog controls and surfaces an error when Not now fails while mounted", async () => {
    const connectLater = vi
      .spyOn(accountApi, "connectLater")
      .mockRejectedValueOnce(new Error("server unavailable"))
      .mockResolvedValueOnce(undefined);
    const onClose = vi.fn();
    const onConnected = vi.fn();

    const user = userEvent.setup();
    render(<ConnectChoice onClose={onClose} onConnected={onConnected} />);

    const notNow = screen.getByRole("button", { name: "Not now" });
    const connect = screen.getByRole("button", { name: "Connect" });

    await user.click(notNow);

    await waitFor(() => expect(connectLater).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(notNow).toBeEnabled());
    expect(connect).toBeEnabled();
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByText(/Nothing was changed\./)).toBeVisible();

    await user.click(notNow);
    await waitFor(() => expect(connectLater).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(notNow).toBeEnabled();
  });
});
