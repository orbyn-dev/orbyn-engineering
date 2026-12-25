import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { installMockFetch, setViewportWidth } from "../../../test-support";
import { useUi } from "../../../product/state/ui";
import "../../routeScreens.test-support";
import { App } from "../../App";

beforeEach(() => {
  installMockFetch();
  useUi.getState().setPrefs({ welcomeDone: true });
});

afterEach(() => {
  setViewportWidth(1200);
});

const sidebar = () => document.querySelector("nav.sidebar") as HTMLElement | null;

describe("mobile drawer focus trap and phone topbar (#4834)", () => {
  it("UX-006: moves focus inside the drawer, traps Tab/Shift+Tab, marks main and titlebar-end inert, and returns focus on Escape at 640px and 390px", async () => {
    for (const width of [640, 390]) {
      setViewportWidth(width);
      const user = userEvent.setup();
      const { container, unmount } = render(<App />);
      const toggle = await screen.findByRole("button", { name: "Show sidebar" }, { timeout: 8000 });
      await user.click(toggle);
      const drawer = container.querySelector(".sidebar-drawer") as HTMLElement;
      expect(drawer).toHaveAttribute("role", "dialog");
      expect(drawer).toHaveAttribute("aria-modal", "true");
      expect(container.querySelector("main")).toHaveAttribute("inert");
      expect(container.querySelector(".titlebar-end")).toHaveAttribute("inert");
      expect(drawer.contains(document.activeElement)).toBe(true);
      await user.tab({ shift: true });
      expect(document.activeElement).toBe(toggle);
      await user.tab();
      expect(drawer.contains(document.activeElement)).toBe(true);
      await user.tab({ shift: true });
      expect(document.activeElement).toBe(toggle);
      await user.tab({ shift: true });
      expect(drawer.contains(document.activeElement)).toBe(true);
      await user.keyboard("{Escape}");
      await waitFor(() => expect(sidebar()).not.toBeInTheDocument());
      expect(container.querySelector("main")).not.toHaveAttribute("inert");
      expect(container.querySelector(".titlebar-end")).not.toHaveAttribute("inert");
      expect(toggle).toHaveFocus();
      unmount();
    }
  });

  it("UX-114: hides duplicate TitleBar Back/Forward buttons on phone layouts", async () => {
    setViewportWidth(390);
    render(<App />);
    await screen.findByRole("button", { name: "Show sidebar" }, { timeout: 8000 });
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Forward" })).toBeNull();
  });

  it("does not hijack Tab/Shift+Tab or Escape from a nested dialog or open menu while the drawer is open", async () => {
    setViewportWidth(390);
    const user = userEvent.setup();
    render(<App />);
    const toggle = await screen.findByRole("button", { name: "Show sidebar" }, { timeout: 8000 });
    await user.click(toggle);

    const dialog = document.createElement("dialog");
    dialog.open = true;
    const first = document.createElement("button");
    first.textContent = "Inside dialog A";
    const second = document.createElement("button");
    second.textContent = "Inside dialog B";
    dialog.append(first, second);
    document.body.append(dialog);
    try {
      first.focus();
      await user.tab();
      expect(document.activeElement).toBe(second);
      await user.tab({ shift: true });
      expect(document.activeElement).toBe(first);
      await user.keyboard("{Escape}");
      expect(sidebar()).toBeInTheDocument();
    } finally {
      dialog.remove();
    }

    const menu = document.createElement("div");
    menu.setAttribute("data-menu-root", "");
    const itemA = document.createElement("button");
    itemA.textContent = "Menu A";
    const itemB = document.createElement("button");
    itemB.textContent = "Menu B";
    menu.append(itemA, itemB);
    document.body.append(menu);
    try {
      itemA.focus();
      await user.tab();
      expect(document.activeElement).toBe(itemB);
      await user.tab({ shift: true });
      expect(document.activeElement).toBe(itemA);
      await user.keyboard("{Escape}");
      expect(sidebar()).toBeInTheDocument();
    } finally {
      menu.remove();
    }
  });
});
