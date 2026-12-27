import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import { installMockFetch } from "../../test-support";
import { accountApi } from "./api";
import { clearConnectRequest, requestConnect, takeConnectRequest } from "./changes";
import { AccountSection } from "./AccountSection";
import { ConnectChoice } from "./ConnectDialogs";
import { SyncFooter, SyncTitleButton, useSignedInAccount } from "./SyncLine";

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

it("keeps Sync open when the sidebar finishes entering but closes it on a later resize", async () => {
  mock.reset("account");
  await fetch("/api/account/sign-in", { method: "POST", body: JSON.stringify({ email: "dev@example.com", password: "correct horse battery" }) });
  const user = userEvent.setup();
  const view = await accountApi.view();
  render(<nav className="sidebar"><SyncFooter view={view} settingsCurrent={false} reload={vi.fn()} /></nav>);
  const trigger = screen.getByRole("button", { name: "Account and sync: Synced" });
  let rect = new DOMRect(12.775, 674, 166, 32);
  vi.spyOn(trigger, "getBoundingClientRect").mockImplementation(() => rect);
  const settle = () => { rect = new DOMRect(14, 674, 166, 32); };
  const unrelated = vi.fn();
  Object.defineProperty(screen.getByRole("navigation"), "getAnimations", { value: () => [
    { transitionProperty: "translate", finish: settle },
    { transitionProperty: "opacity", finish: unrelated },
  ] });
  let notify!: () => void;
  vi.stubGlobal("ResizeObserver", class {
    constructor(callback: () => void) { notify = callback; }
    observe() {}
    disconnect() {}
  });
  try {
    await user.click(trigger);
    // The first observer delivery can see the resting position after an earlier click.
    settle();
    act(notify);
    expect(screen.getByRole("dialog", { name: "Sync" })).toHaveStyle({ left: "14px" });
    expect(unrelated).not.toHaveBeenCalled();
    rect = new DOMRect(14, 674, 192, 32);
    act(notify);
    expect(screen.queryByRole("dialog", { name: "Sync" })).toBeNull();
    expect(trigger).toHaveFocus();
  } finally {
    vi.unstubAllGlobals();
  }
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

  it("UX-420: clamps SyncPopover horizontally within [8, viewportWidth - 8] on phones and restores focus on Escape", async () => {
    mock.reset("account");
    await fetch("/api/account/sign-in", { method: "POST", body: JSON.stringify({ email: "dev@example.com", password: "correct horse battery" }) });
    const prevWidth = window.innerWidth;
    Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: 390 });
    try {
      const user = userEvent.setup();
      render(<Narrow />);
      const trigger = await screen.findByRole("button", { name: "Sync: Synced" });
      vi.spyOn(trigger, "getBoundingClientRect").mockReturnValue({
        x: 260, y: 8, width: 30, height: 30, top: 8, left: 260, right: 290, bottom: 38, toJSON: () => ({}),
      });
      await user.click(trigger);
      const popover = await screen.findByRole("dialog", { name: "Sync" });
      expect(popover.style.left).toBe("8px");
      expect(popover.style.right).toBe("");
      expect(popover.style.top).toBe("46px");

      await user.keyboard("{Escape}");
      await waitFor(() => expect(screen.queryByRole("dialog", { name: "Sync" })).toBeNull());
      expect(trigger).toHaveFocus();

      // Near the right edge of a 390px viewport, clamp so left + 304 <= 390 - 8 (78px).
      vi.spyOn(trigger, "getBoundingClientRect").mockReturnValue({
        x: 358, y: 8, width: 30, height: 30, top: 8, left: 358, right: 388, bottom: 38, toJSON: () => ({}),
      });
      await user.click(trigger);
      const rightClamped = await screen.findByRole("dialog", { name: "Sync" });
      expect(rightClamped.style.left).toBe("78px");
      await user.keyboard("{Escape}");
      await waitFor(() => expect(screen.queryByRole("dialog", { name: "Sync" })).toBeNull());

      // Under root CSS zoom: 1.25 on a 500px window (400px local width), divide rect coordinates by 1.25 and clamp to [8, 88].
      Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: 500 });
      document.documentElement.style.setProperty("zoom", "1.25");
      vi.spyOn(trigger, "getBoundingClientRect").mockReturnValue({
        x: 455, y: 10, width: 37.5, height: 40, top: 10, left: 455, right: 492.5, bottom: 50, toJSON: () => ({}),
      });
      await user.click(trigger);
      const zoomed = await screen.findByRole("dialog", { name: "Sync" });
      expect(zoomed.style.left).toBe("88px");
      expect(zoomed.style.top).toBe("48px");
    } finally {
      document.documentElement.style.removeProperty("zoom");
      Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: prevWidth });
    }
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
