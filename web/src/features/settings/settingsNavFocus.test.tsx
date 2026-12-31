import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { SettingsPage } from "./SettingsPage";

beforeEach(() => {
  vi.unstubAllGlobals();
  installMockFetch();
  window.location.hash = "";
  Element.prototype.scrollIntoView = vi.fn();
});

const readCss = (path: string) => readFileSync(join(process.cwd(), "src", path), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

function observeWidth(width: number) {
  class Measured {
    constructor(private readonly cb: ResizeObserverCallback) {}
    observe() { this.cb([{ contentRect: { width } } as ResizeObserverEntry], this as unknown as ResizeObserver); }
    disconnect() {}
    unobserve() {}
  }
  vi.stubGlobal("ResizeObserver", Measured);
}

describe("the wide settings panel", () => {
  it("lists the 8 calm top-level Settings sections with zero outbound eject links", async () => {
    render(<SettingsPage section="providers" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    const links = within(nav).getAllByRole("link").map((link) => link.textContent);
    expect(links).toEqual([
      "General",
      "Keybindings",
      "Crew & Bots",
      "Providers & Models",
      "Projects",
      "Permissions & Safety",
      "Vault",
      "System",
    ]);
    expect(within(nav).getAllByRole("link", { current: "page" }).map((link) => link.textContent)).toEqual(["Providers & Models"]);
    expect(nav.querySelectorAll(".settings-leaves")).toHaveLength(0);
    for (const removed of ["Skills", "Memory", "Scheduled tasks", "Archive", "Plugins", "Connections", "Tools and connectors", "Browser", "Labs", "Schedule defaults"]) {
      expect(within(nav).queryByRole("link", { name: removed })).toBeNull();
    }
    expect(screen.queryByRole("navigation", { name: "Settings pages" })).toBeNull();
  });
});

describe("the narrow settings horizontal category strip (UX-060)", () => {
  it("renders a single-tap horizontal category strip at <= 767px with all 8 tabs, aria-current, and auto-scroll", async () => {
    for (const width of [320, 390, 640, 767]) {
      observeWidth(width);
      vi.mocked(Element.prototype.scrollIntoView).mockClear();
      const { unmount } = render(<SettingsPage section="providers" onClose={() => undefined} />);
      const nav = await screen.findByRole("navigation", { name: "Settings sections" });
      expect(nav).toHaveClass("settings-nav-strip");
      expect(within(nav).getAllByRole("link")).toHaveLength(8);
      expect(within(nav).getByRole("link", { name: "Providers & Models" })).toHaveAttribute("aria-current", "page");
      expect(within(nav).getByRole("link", { name: "Vault" })).toHaveAttribute("href", "#/settings/secrets");
      expect(within(nav).getByRole("link", { name: "System" })).toHaveAttribute("href", "#/settings/maintenance");
      expect(Element.prototype.scrollIntoView).toHaveBeenCalledWith({ inline: "nearest", block: "nearest" });
      expect(screen.queryByRole("button", { name: "Open Settings navigation" })).toBeNull();
      expect(document.querySelector(".settings-narrow-bar")).toBeNull();
      expect(document.querySelector(".settings-scrim")).toBeNull();
      expect(screen.getByRole("button", { name: "Return to workspace" })).toBeVisible();
      unmount();
    }
  });

  it("leaves search and strip search focus alone while the IME owns the keyboard", async () => {
    observeWidth(320);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    fireEvent.click(await screen.findByRole("button", { name: "Search settings" }));
    const search = screen.getByRole("combobox", { name: "Search settings" });
    search.focus();
    fireEvent.change(search, { target: { value: "shortcut" } });
    const active = search.getAttribute("aria-activedescendant");
    expect(active).toBeTruthy();
    for (const key of ["ArrowDown", "ArrowUp", "Enter", "Escape"]) {
      fireEvent.keyDown(search, { key, isComposing: true });
      expect(search).toHaveAttribute("aria-activedescendant", active);
      expect(search).toHaveValue("shortcut");
      expect(search).toHaveFocus();
    }
    fireEvent.keyDown(search, { key: "Escape" });
    expect(search).toHaveValue("");
    fireEvent.keyDown(search, { key: "Escape", isComposing: true });
    expect(search).toHaveFocus();
  });

  it("opens and closes narrow search via button or shortcut, and returns focus on Escape", async () => {
    const user = userEvent.setup();
    observeWidth(390);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    const searchToggle = await screen.findByRole("button", { name: "Search settings" });
    expect(searchToggle).toHaveAttribute("aria-expanded", "false");

    await user.click(searchToggle);
    const search = await screen.findByRole("combobox", { name: "Search settings" });
    expect(search).toHaveFocus();
    await user.type(search, "shortcut");
    const results = within(screen.getByRole("listbox", { name: "Search results" }));
    expect(results.getByRole("option", { name: "Keybindings" })).toBeVisible();
    results.getByRole("option", { name: "Keybindings" }).addEventListener("click", (event) => event.preventDefault());
    await user.click(results.getByRole("option", { name: "Keybindings" }));
    expect(screen.queryByRole("combobox", { name: "Search settings" })).toBeNull();

    fireEvent.keyDown(document, { key: "f", metaKey: true });
    const reopened = await screen.findByRole("combobox", { name: "Search settings" });
    expect(reopened).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("combobox", { name: "Search settings" })).toBeNull();
    expect(screen.getByRole("button", { name: "Search settings" })).toHaveFocus();
  });

  it("reveals the strip link that keyboard focus reaches", async () => {
    observeWidth(390);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    const last = within(nav).getByRole("link", { name: "System" });
    vi.mocked(Element.prototype.scrollIntoView).mockClear();
    last.focus();
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledTimes(1);
    expect(Element.prototype.scrollIntoView).toHaveBeenLastCalledWith({ inline: "nearest", block: "nearest" });
  });

  it("uses the narrow strip at <= 767px and restores the desktop sidebar from 768px", async () => {
    const pages = readCss("features/settings/styles/settings-extras.css");
    expect(pages).toContain('.settings-page[data-narrow="true"]');
    expect(pages).not.toMatch(/@media\s*\(max-width:\s*(?:599|767)px\)/);

    for (const width of [768, 1024]) {
      setViewportWidth(width);
      observeWidth(width);
      const { container, unmount } = render(<SettingsPage section="general" onClose={() => undefined} />);
      const nav = await screen.findByRole("navigation", { name: "Settings sections" });
      expect(nav).toHaveClass("settings-nav");
      expect(container.querySelector(".settings-page")).not.toHaveAttribute("data-narrow");
      unmount();
    }

    for (const width of [600, 767]) {
      setViewportWidth(width);
      observeWidth(width);
      const { container, unmount } = render(<SettingsPage section="general" onClose={() => undefined} />);
      const nav = await screen.findByRole("navigation", { name: "Settings sections" });
      expect(nav).toHaveClass("settings-nav-strip");
      expect(container.querySelector(".settings-page")).toHaveAttribute("data-narrow", "true");
      unmount();
    }
  });

  it("UX-152 & UX-153: exposes bilateral scroll-fade attributes, proximity snap CSS, and a visible scoped Settings search label", async () => {
    observeWidth(390);
    render(<SettingsPage section="providers" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    Object.defineProperty(nav, "scrollWidth", { configurable: true, value: 900 });
    Object.defineProperty(nav, "clientWidth", { configurable: true, value: 240 });
    Object.defineProperty(nav, "scrollLeft", { configurable: true, writable: true, value: 0 });
    fireEvent.scroll(nav);
    expect(nav).not.toHaveAttribute("data-scroll-left");
    expect(nav).toHaveAttribute("data-scroll-right", "true");
    nav.scrollLeft = 120;
    fireEvent.scroll(nav);
    expect(nav).toHaveAttribute("data-scroll-left", "true");
    expect(nav).toHaveAttribute("data-scroll-right", "true");
    nav.scrollLeft = 660;
    fireEvent.scroll(nav);
    expect(nav).toHaveAttribute("data-scroll-left", "true");
    expect(nav).not.toHaveAttribute("data-scroll-right");

    const searchBtn = screen.getByRole("button", { name: "Search settings" });
    expect(searchBtn).toHaveTextContent("Search settings");
    fireEvent.click(searchBtn);
    expect(screen.getByRole("button", { name: "Close settings search" })).toHaveTextContent("Close");

    const extras = readCss("features/settings/styles/settings-extras.css");
    expect(extras).toMatch(/\.settings-nav-strip\s*\{[^}]*scroll-snap-type:\s*x proximity;/);
    expect(extras).toMatch(/\.settings-nav-strip\[data-scroll-left="true"\]/);
    expect(extras).toMatch(/\.settings-nav-strip\[data-scroll-left="true"\]\[data-scroll-right="true"\]/);
    expect(extras).toMatch(/\.settings-nav-strip a\s*\{[^}]*scroll-snap-align:\s*start;/);
  });
});
