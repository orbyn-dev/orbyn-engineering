import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch, setViewportWidth } from "../../../test-support";
import { useSidebarDrawer } from "../../../product/shell/sidebarDrawer";
import { useUi } from "../../../product/state/ui";
import "../../routeScreens.test-support";
import { App } from "../../App";

const originalPlatform = Object.getOwnPropertyDescriptor(Navigator.prototype, "platform");

const restorePlatform = () => {
  if (originalPlatform) Object.defineProperty(Navigator.prototype, "platform", originalPlatform);
};

const drawerSidebar = () => document.querySelector(".sidebar-drawer nav.sidebar") as HTMLElement | null;

async function openDrawer(width = 390) {
  setViewportWidth(width);
  window.location.hash = "#/threads/t-done";
  const user = userEvent.setup();
  const view = render(<App />);
  const toggle = await screen.findByRole("button", { name: "Show sidebar" }, { timeout: 8000 });
  await user.click(toggle);
  const nav = drawerSidebar();
  expect(nav).not.toBeNull();
  await within(nav!).findByRole("link", { name: /Explain how the event log resumes/ });
  return { user, toggle, nav: nav!, ...view };
}

beforeEach(() => {
  installMockFetch();
  useSidebarDrawer.setState({ open: false });
  useUi.getState().setPrefs({ welcomeDone: true });
});

afterEach(() => {
  cleanup();
  restorePlatform();
  vi.restoreAllMocks();
  useSidebarDrawer.setState({ open: false });
  window.location.hash = "";
  setViewportWidth(1200);
});

describe("narrow chat drawer Snooze and multi-select clicks (UX-592)", () => {
  it("keeps the drawer open on pointer Snooze for active and inactive rows, and keeps Escape layered", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const { user, toggle, nav, container } = await openDrawer(320);
    fetchSpy.mockClear();

    for (const title of ["Explain how the event log resumes", "Tool call states"]) {
      const snoozeBtn = within(nav).getByRole("button", { name: `Snooze chat: ${title}` });
      await user.click(snoozeBtn);

      expect(await screen.findByRole("menu", { name: "Snooze chat" })).toBeInTheDocument();
      expect(drawerSidebar()).toBeInTheDocument();
      expect(container.querySelector(".shell")).toHaveAttribute("data-drawer", "open");
      expect(window.location.hash).toBe("#/threads/t-done");
      expect(toggle).not.toHaveFocus();

      // First Escape closes only the Snooze menu; drawer remains open.
      await user.keyboard("{Escape}");
      await waitFor(() => expect(screen.queryByRole("menu", { name: "Snooze chat" })).toBeNull());
      expect(drawerSidebar()).toBeInTheDocument();
    }

    const writes = fetchSpy.mock.calls.filter(([, init]) => (init?.method ?? "GET") !== "GET");
    expect(writes).toHaveLength(0);

    // Second Escape (with no menu open) closes the drawer and restores focus to Show sidebar.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(drawerSidebar()).toBeNull());
    expect(toggle).toHaveFocus();
  });

  it("keeps the drawer open when activating Snooze via Enter", async () => {
    const { user, toggle, nav, container } = await openDrawer(320);
    const snoozeBtn = within(nav).getByRole("button", {
      name: "Snooze chat: Explain how the event log resumes",
    });

    snoozeBtn.focus();
    await user.keyboard("{Enter}");

    expect(await screen.findByRole("menu", { name: "Snooze chat" })).toBeInTheDocument();
    expect(drawerSidebar()).toBeInTheDocument();
    expect(container.querySelector(".shell")).toHaveAttribute("data-drawer", "open");
    expect(window.location.hash).toBe("#/threads/t-done");
    expect(toggle).not.toHaveFocus();
  });

  it("keeps the drawer open on Ctrl-click, Shift-click, deselection, and bulk context menu", async () => {
    const { toggle, nav, container } = await openDrawer(390);
    const activeLink = within(nav).getByRole("link", { name: /Explain how the event log resumes/ });
    const otherLink = within(nav).getByRole("link", { name: /Tool call states/ });
    const thirdLink = within(nav).getByRole("link", { name: /Summaries by action/ });

    // Ctrl-click selects active row without closing drawer or navigating.
    fireEvent.click(activeLink, { ctrlKey: true });
    expect(drawerSidebar()).toBeInTheDocument();
    expect(activeLink.closest("li")).toHaveAttribute("data-selected", "true");
    expect(window.location.hash).toBe("#/threads/t-done");
    expect(toggle).not.toHaveFocus();

    // Ctrl-click again deselects it while keeping drawer open.
    fireEvent.click(activeLink, { ctrlKey: true });
    expect(drawerSidebar()).toBeInTheDocument();
    expect(activeLink.closest("li")).not.toHaveAttribute("data-selected");

    // Ctrl-click inactive row then Shift-click another row to select a range.
    fireEvent.click(otherLink, { ctrlKey: true });
    fireEvent.click(thirdLink, { shiftKey: true });
    expect(drawerSidebar()).toBeInTheDocument();
    expect(container.querySelector(".shell")).toHaveAttribute("data-drawer", "open");
    expect(otherLink.closest("li")).toHaveAttribute("data-selected", "true");
    expect(thirdLink.closest("li")).toHaveAttribute("data-selected", "true");
    expect(window.location.hash).toBe("#/threads/t-done");

    // Context menu on the multi-selection opens bulk menu inside the still-open drawer.
    fireEvent.contextMenu(thirdLink, { clientX: 20, clientY: 20 });
    expect(await screen.findByRole("menu", { name: "Actions for 2 chats" })).toBeInTheDocument();
    expect(drawerSidebar()).toBeInTheDocument();
  });

  it("keeps the drawer open on Cmd-click (macOS and non-macOS) and Alt-click", async () => {
    Object.defineProperty(Navigator.prototype, "platform", { configurable: true, get: () => "MacIntel" });
    const { toggle, nav } = await openDrawer(390);
    const activeLink = within(nav).getByRole("link", { name: /Explain how the event log resumes/ });
    const otherLink = within(nav).getByRole("link", { name: /Tool call states/ });

    fireEvent.click(activeLink, { metaKey: true });
    expect(drawerSidebar()).toBeInTheDocument();
    expect(activeLink.closest("li")).toHaveAttribute("data-selected", "true");
    expect(window.location.hash).toBe("#/threads/t-done");
    expect(toggle).not.toHaveFocus();

    fireEvent.click(otherLink, { ctrlKey: true });
    expect(drawerSidebar()).toBeInTheDocument();
    fireEvent.click(otherLink, { altKey: true });
    expect(drawerSidebar()).toBeInTheDocument();
  });

  it("still closes the drawer on ordinary navigation clicks to another chat or the active chat", async () => {
    const { user, nav } = await openDrawer(390);
    const otherLink = within(nav).getByRole("link", { name: /Tool call states/ });

    await user.click(otherLink);
    await waitFor(() => expect(drawerSidebar()).toBeNull());
    await waitFor(() => expect(window.location.hash).toBe("#/threads/t-tools"));

    // Reopen drawer and plain-click the currently active row; drawer still closes.
    const reopen = await screen.findByRole("button", { name: "Show sidebar" });
    await user.click(reopen);
    const reopenedNav = drawerSidebar()!;
    expect(reopenedNav).toBeInTheDocument();
    await user.click(within(reopenedNav).getByRole("link", { name: /Tool call states/ }));
    await waitFor(() => expect(drawerSidebar()).toBeNull());
    expect(reopen).toHaveFocus();
  });
});
