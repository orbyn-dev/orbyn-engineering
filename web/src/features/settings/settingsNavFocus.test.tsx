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
      "Crew & Bots",
      "Orbyn Harness",
      "Providers & Models",
      "Permissions & Safety",
      "Vault",
      "Usage & Budgets",
      "System & Shortcuts",
    ]);
    expect(within(nav).getAllByRole("link", { current: "page" }).map((link) => link.textContent)).toEqual(["Providers & Models"]);
    expect(nav.querySelectorAll(".settings-leaves")).toHaveLength(0);
    for (const removed of ["Skills", "Memory", "Scheduled tasks", "Archive", "Plugins", "Connections", "Tools and connectors", "Browser", "Labs", "Schedule defaults"]) {
      expect(within(nav).queryByRole("link", { name: removed })).toBeNull();
    }
    expect(screen.queryByRole("navigation", { name: "Settings pages" })).toBeNull();
  });

  it("marks the parent page while one of its sub-pages is open", async () => {
    render(<SettingsPage section="general" sub="theme-editor" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByRole("link", { current: "page" })).toHaveTextContent("General");
    expect(within(nav).getAllByRole("link", { current: "page" })).toHaveLength(1);
  });
});

describe("the narrow settings navigation drawer (settings-sidebar-narrow)", () => {
  it("shows the Open Settings navigation bar and opens the drawer with all 8 tabs", async () => {
    const user = userEvent.setup();
    observeWidth(390);
    render(<SettingsPage section="providers" onClose={() => undefined} />);
    const toggle = await screen.findByRole("button", { name: "Open Settings navigation" });
    expect(toggle).toBeVisible();
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByText("Settings · Providers & Models")).toBeVisible();
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Settings pages" })).toBeNull();
    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    expect(nav).toBeVisible();
    expect(within(nav).getAllByRole("link")).toHaveLength(8);
    expect(within(nav).getByRole("link", { name: "Providers & Models" })).toHaveAttribute("aria-current", "page");
    expect(within(nav).getByRole("link", { name: "Vault" })).toHaveAttribute("href", "#/settings/secrets");
    expect(within(nav).getByRole("link", { name: "System & Shortcuts" })).toHaveAttribute("href", "#/settings/maintenance");
    expect(within(nav).getByRole("link", { name: "Providers & Models" })).toHaveFocus();
    expect(document.querySelector(".settings-scrim")).not.toBeNull();
    expect(document.querySelector(".settings-main")).toHaveAttribute("inert");
  });

  it("closes on Escape or a scrim click and gives focus back to the Open Settings navigation button", async () => {
    const user = userEvent.setup();
    observeWidth(390);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    const toggle = await screen.findByRole("button", { name: "Open Settings navigation" });
    await user.click(toggle);
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(toggle).toHaveFocus();
    await user.click(toggle);
    await user.click(document.querySelector<HTMLElement>(".settings-scrim")!);
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
    expect(toggle).toHaveFocus();
  });

  it("closes when a page, a search result or a search section is chosen", async () => {
    const user = userEvent.setup();
    observeWidth(390);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    const toggle = await screen.findByRole("button", { name: "Open Settings navigation" });
    await user.click(toggle);
    const page = within(screen.getByRole("navigation", { name: "Settings sections" })).getByRole("link", { name: "Vault" });
    page.addEventListener("click", (event) => event.preventDefault());
    await user.click(page);
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();

    await user.click(toggle);
    await user.type(screen.getByRole("combobox", { name: "Search settings" }), "shortcut");
    const results = within(screen.getByRole("listbox", { name: "Search results" }));
    expect(results.getByRole("option", { name: "System & Shortcuts" })).toBeVisible();
    results.getByRole("option", { name: "System & Shortcuts" }).addEventListener("click", (event) => event.preventDefault());
    await user.click(results.getByRole("option", { name: "System & Shortcuts" }));
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
  });

  it("opens the drawer and focuses search from the search shortcut", async () => {
    observeWidth(390);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    await screen.findByRole("button", { name: "Open Settings navigation" });
    fireEvent.keyDown(document, { key: "f", metaKey: true });
    const search = await screen.findByRole("combobox", { name: "Search settings" });
    expect(search).toHaveFocus();
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
  });

  it("leaves search and drawer focus alone while the IME owns the keyboard", async () => {
    observeWidth(320);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    fireEvent.click(await screen.findByRole("button", { name: "Open Settings navigation" }));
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

  it("reveals the nav row that keyboard focus reaches", async () => {
    observeWidth(390);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    fireEvent.click(await screen.findByRole("button", { name: "Open Settings navigation" }));
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    const last = within(nav).getByRole("link", { name: "System & Shortcuts" });
    vi.mocked(Element.prototype.scrollIntoView).mockClear();
    last.focus();
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledTimes(1);
    expect(Element.prototype.scrollIntoView).toHaveBeenLastCalledWith({ block: "nearest" });
  });

  it("shows the narrow bar and hides the sidebar at <= 640 px, and keeps the sidebar + breadcrumb from 641 px", async () => {
    const pages = readCss("features/settings/styles/settings-extras.css");
    expect(pages).toContain("@media (max-width: 640px)");
    expect(pages).not.toMatch(/@media\s*\(max-width:\s*599px\)/);

    for (const width of [641, 768]) {
      setViewportWidth(width);
      observeWidth(width);
      expect(window.matchMedia("(max-width: 640px)").matches).toBe(false);
      const { unmount } = render(<SettingsPage section="general" sub="theme-editor" onClose={() => undefined} />);
      const crumbs = await screen.findByRole("navigation", { name: "Breadcrumb" });
      expect(within(crumbs).getByRole("link", { name: "Settings" })).toBeVisible();
      expect(within(crumbs).getByRole("link", { name: "General" })).toBeVisible();
      expect(within(crumbs).getByText("Theme editor")).toHaveAttribute("aria-current", "page");
      expect(screen.queryByRole("link", { name: /^Back to/ })).toBeNull();
      expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
      expect(screen.queryByRole("button", { name: "Open Settings navigation" })).toBeNull();
      unmount();
    }

    for (const width of [600, 640]) {
      setViewportWidth(width);
      observeWidth(width);
      expect(window.matchMedia("(max-width: 640px)").matches).toBe(true);
      const { unmount } = render(<SettingsPage section="general" sub="theme-editor" onClose={() => undefined} />);
      expect(await screen.findByRole("link", { name: "Back to General" })).toBeVisible();
      expect(screen.queryByRole("navigation", { name: "Breadcrumb" })).toBeNull();
      const toggle = screen.getByRole("button", { name: "Open Settings navigation" });
      expect(toggle).toBeVisible();
      expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
      fireEvent.click(toggle);
      expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
      unmount();
    }
  });
});
