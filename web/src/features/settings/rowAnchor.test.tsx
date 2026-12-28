import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch } from "../../test-support";
import { useQuickLauncher } from "../launcher/runtime";
import { DEFAULT_QUICK_LAUNCHER_SHORTCUT } from "../launcher/types";
import { SettingsPage } from "./SettingsPage";

beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
  Element.prototype.scrollIntoView = vi.fn();
});

const ringed = () => document.querySelector<HTMLElement>('[data-anchored="true"]');

describe("a deep link to a row (pb-k55-row-anchor)", () => {
  it("opens the page, scrolls the row to the middle, focuses it and rings it", async () => {
    render(<SettingsPage section="general" row="word-wrap" onClose={() => undefined} />);
    await waitFor(() => expect(ringed()).not.toBeNull());
    const row = ringed()!;
    expect(row.id).toBe("chat-word-wrap");
    expect(row).toHaveFocus();
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledWith({ block: "center" });
    expect(screen.getByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
  });

  it("keeps the ring with no timer, and takes it away on the next click", async () => {
    const user = userEvent.setup();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      render(<SettingsPage section="general" row="word-wrap" onClose={() => undefined} />);
      await waitFor(() => expect(ringed()).not.toBeNull());
      await act(async () => { vi.advanceTimersByTime(60_000); });
      expect(ringed()).not.toBeNull();
      await user.click(document.body);
      expect(ringed()).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("takes the ring away on the next key", async () => {
    const user = userEvent.setup();
    render(<SettingsPage section="general" row="word-wrap" onClose={() => undefined} />);
    await waitFor(() => expect(ringed()).not.toBeNull());
    await user.keyboard("{Shift}");
    expect(ringed()).toBeNull();
  });

  it("takes the ring away when the row loses focus", async () => {
    render(<SettingsPage section="general" row="word-wrap" onClose={() => undefined} />);
    await waitFor(() => expect(ringed()).not.toBeNull());
    act(() => ringed()!.blur());
    expect(ringed()).toBeNull();
  });

  it("rings nothing for a row the page does not have, or a name that is only a property name", async () => {
    for (const row of ["no-such-row", "constructor", "word-wrap-x"]) {
      const { unmount } = render(<SettingsPage section="general" row={row} onClose={() => undefined} />);
      await screen.findByRole("heading", { level: 1 });
      await act(async () => {
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();
      });
      expect(ringed()).toBeNull();
      expect(screen.getByText("This setting is unavailable. Showing General instead.")).toBeVisible();
      unmount();
    }
  });

  it("does not ring a row of another page", async () => {
    render(<SettingsPage section="secrets" row="word-wrap" onClose={() => undefined} />);
    await screen.findByRole("heading", { level: 1 });
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(ringed()).toBeNull();
  });

  it("canonicalizes retired labs and threads row hashes to their live Settings addresses", async () => {
    window.location.hash = "#/settings/labs/multiline-rows";
    const first = render(<SettingsPage section="general" row="wrap-titles" onClose={() => undefined} />);
    await waitFor(() => expect(window.location.hash).toBe("#/settings/general/wrap-titles"));
    first.unmount();

    window.location.hash = "#/settings/labs/context-window-indicator";
    const second = render(<SettingsPage section="general" row="context-window-indicator" onClose={() => undefined} />);
    await waitFor(() => expect(window.location.hash).toBe("#/settings/general/context-window-indicator"));
    second.unmount();

    window.location.hash = "#/settings/threads/recover-context";
    render(<SettingsPage section="general" row="recover-context" onClose={() => undefined} />);
    await waitFor(() => expect(window.location.hash).toBe("#/settings/general/recover-context"));
    await waitFor(() => expect(ringed()?.id).toBe("chat-recover-context"));
  });

  it("canonicalizes legacy quick-launcher hash and anchors protected-apps without unavailable notes", async () => {
    const prevLauncher = useQuickLauncher.getState();
    useQuickLauncher.setState({
      status: "ready",
      state: {
        supported: true,
        platform: "macos",
        shortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT,
        shortcut_registered: true,
        shortcut_message: null,
      },
    });
    try {
      window.location.hash = "#/settings/general/quick-launcher";
      const first = render(<SettingsPage section="keybindings" row="quick-launcher" onClose={() => undefined} />);
      await waitFor(() => expect(window.location.hash).toBe("#/settings/keybindings/quick-launcher"));
      await waitFor(() => expect(ringed()?.id).toBe("keybindings-quick-launcher"));
      expect(screen.queryByText(/This setting is unavailable/i)).toBeNull();
      first.unmount();
    } finally {
      useQuickLauncher.setState({ status: prevLauncher.status, state: prevLauncher.state });
    }

    window.location.hash = "#/settings/safety/protected-apps";
    render(<SettingsPage section="safety" row="protected-apps" onClose={() => undefined} />);
    await waitFor(() => expect(ringed()?.id).toBe("safety-protected-apps"));
    expect(screen.queryByText(/This setting is unavailable/i)).toBeNull();
  });

  it("UX-223: aligns anchored wrappers taller than the scroll viewport to their start", async () => {
    const rectSpy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("settings-scroll")) {
        return { top: 0, bottom: 500, left: 0, right: 390, width: 390, height: 500, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
      }
      if (this.id === "chat-word-wrap") {
        return { top: 0, bottom: 960, left: 0, right: 358, width: 358, height: 960, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
      }
      return { top: 0, bottom: 0, left: 0, right: 0, width: 0, height: 0, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
    });
    try {
      render(<SettingsPage section="general" row="word-wrap" onClose={() => undefined} />);
      await waitFor(() => expect(ringed()?.id).toBe("chat-word-wrap"));
      expect(Element.prototype.scrollIntoView).toHaveBeenCalledWith({ block: "start" });
      expect(ringed()).toHaveFocus();
    } finally {
      rectSpy.mockRestore();
    }
  });
});
