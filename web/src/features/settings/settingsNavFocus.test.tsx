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
  it("lists only live Settings pages under their group headings with zero outbound eject links", async () => {
    render(<SettingsPage section="chat" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    const listed = within(nav).getAllByRole("group").map((group) => [
      document.getElementById(group.getAttribute("aria-labelledby")!)?.textContent,
      within(group).getAllByRole("link").map((link) => link.textContent),
    ]);
    // Crew and Account stay out until the service says they are on; outbound eject links stay out of the sidebar.
    expect(listed).toEqual([
      ["Preferences", ["General", "Appearance", "Keybindings"]],
      ["Workspace & AI", ["Chat & Threads", "Providers & Models", "Projects", "Git & Pull Requests"]],
      ["Privacy & System", ["Privacy & Redaction", "System & About"]],
    ]);
    expect(within(nav).getAllByRole("link", { current: "page" }).map((link) => link.textContent)).toEqual(["Chat & Threads"]);
    expect(nav.querySelectorAll(".settings-leaves")).toHaveLength(0);
    for (const removed of ["Skills", "Memory", "Usage", "Scheduled tasks", "Archive", "Plugins", "Connections", "Tools and connectors", "Browser", "Labs", "Schedule defaults"]) {
      expect(within(nav).queryByRole("link", { name: removed })).toBeNull();
    }
    expect(screen.queryByRole("navigation", { name: "Settings pages" })).toBeNull();
  });

  it("marks the parent page while one of its sub-pages is open", async () => {
    render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByRole("link", { current: "page" })).toHaveTextContent("Appearance");
    expect(within(nav).getAllByRole("link", { current: "page" })).toHaveLength(1);
  });
});

describe("the narrow settings navigation drawer (settings-sidebar-narrow)", () => {
  it("shows the Open Settings navigation bar and opens the drawer with its full grouped list", async () => {
    const user = userEvent.setup();
    observeWidth(390);
    render(<SettingsPage section="chat" onClose={() => undefined} />);
    const toggle = await screen.findByRole("button", { name: "Open Settings navigation" });
    expect(toggle).toBeVisible();
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByText("Settings · Chat & Threads")).toBeVisible();
    // Closed, the drawer is hidden from the accessibility tree; the old chip strip and its page row are gone.
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Settings pages" })).toBeNull();
    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    expect(nav).toBeVisible();
    expect(within(nav).getAllByRole("group")).toHaveLength(3);
    expect(within(nav).getByRole("link", { name: "Chat & Threads" })).toHaveAttribute("aria-current", "page");
    expect(within(nav).getByRole("link", { name: "Providers & Models" })).toHaveAttribute("href", "#/settings/providers");
    expect(within(nav).getByRole("link", { name: "System & About" })).toHaveAttribute("href", "#/settings/maintenance");
    expect(nav.querySelectorAll(".settings-leaves")).toHaveLength(0);
    expect(within(nav).getByRole("link", { name: "Chat & Threads" })).toHaveFocus();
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
    const page = within(screen.getByRole("navigation", { name: "Settings sections" })).getByRole("link", { name: "Appearance" });
    page.addEventListener("click", (event) => event.preventDefault());
    await user.click(page);
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();

    await user.click(toggle);
    await user.type(screen.getByRole("combobox", { name: "Search settings" }), "shortcut");
    const results = within(screen.getByRole("listbox", { name: "Search results" }));
    expect(results.getByRole("option", { name: "Keybindings" })).toBeVisible();
    results.getByRole("option", { name: "Keybindings" }).addEventListener("click", (event) => event.preventDefault());
    await user.click(results.getByRole("option", { name: "Keybindings" }));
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

  it("reveals the nav row that keyboard focus reaches", async () => {
    observeWidth(390);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    fireEvent.click(await screen.findByRole("button", { name: "Open Settings navigation" }));
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    const last = within(nav).getByRole("link", { name: "System & About" });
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
      const { unmount } = render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
      const crumbs = await screen.findByRole("navigation", { name: "Breadcrumb" });
      expect(within(crumbs).getByRole("link", { name: "Settings" })).toBeVisible();
      expect(within(crumbs).getByRole("link", { name: "Appearance" })).toBeVisible();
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
      const { unmount } = render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
      expect(await screen.findByRole("link", { name: "Back to Appearance" })).toBeVisible();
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
