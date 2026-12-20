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
  it("lists every page under its group heading, and the pages outside Settings after them", async () => {
    render(<SettingsPage section="chat" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    const listed = within(nav).getAllByRole("group").map((group) => [
      document.getElementById(group.getAttribute("aria-labelledby")!)?.textContent,
      within(group).getAllByRole("link").map((link) => link.textContent),
    ]);
    // Crew and Account stay out until the service says they are on.
    expect(listed).toEqual([
      ["General", ["Overview", "Appearance", "Keybindings", "About"]],
      ["Chat & Code", ["Chat", "Threads", "Diffs & pull requests", "Archive"]],
      ["Projects", ["Projects", "Source control", "Worktrees", "Skills", "Memory"]],
      ["Crew & automation", ["Schedule defaults", "Scheduled tasks"]],
      ["Connections & access", ["Providers", "Connections", "Tools and connectors", "Browser", "Secrets", "Plugins"]],
      ["Account & usage", ["Maintenance", "Labs", "Usage"]],
    ]);
    expect(within(nav).getAllByRole("link", { current: "page" }).map((link) => link.textContent)).toEqual(["Chat"]);
    expect(within(nav).getByRole("link", { name: "Archive" })).toHaveAttribute("href", "#/archive");
    expect(screen.queryByRole("navigation", { name: "Settings pages" })).toBeNull();
  });

  it("marks the parent page while one of its sub-pages is open", async () => {
    render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByRole("link", { current: "page" })).toHaveTextContent("Appearance");
  });

  it("marks only the section link current when a destination shares its name", async () => {
    render(<SettingsPage section="tasks" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByRole("link", { name: "Schedule defaults" })).toHaveAttribute("aria-current", "page");
    expect(within(nav).getByRole("link", { name: "Scheduled tasks" })).not.toHaveAttribute("aria-current");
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
    expect(screen.getByText("Settings · Chat")).toBeVisible();
    // Closed, the drawer is hidden from the accessibility tree; the old chip strip and its page row are gone.
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Settings pages" })).toBeNull();
    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    expect(nav).toBeVisible();
    expect(within(nav).getAllByRole("group")).toHaveLength(6);
    expect(within(nav).getByRole("link", { name: "Chat" })).toHaveAttribute("aria-current", "page");
    expect(within(nav).getByRole("link", { name: "Providers" })).toHaveAttribute("href", "#/settings/providers");
    expect(within(nav).getByRole("link", { name: "Connections" })).toHaveAttribute("href", "#/settings/connections");
    expect(within(nav).getByRole("link", { name: "Archive" })).toHaveAttribute("href", "#/archive");
    expect(within(nav).getByRole("link", { name: "Chat" })).toHaveFocus();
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
    await user.type(screen.getByRole("searchbox", { name: "Search settings" }), "shortcut");
    const results = within(screen.getByLabelText("Search results"));
    expect(results.getByRole("link", { name: "Keybindings" })).toBeVisible();
    results.getByRole("link", { name: "Keybindings" }).addEventListener("click", (event) => event.preventDefault());
    await user.click(results.getByRole("link", { name: "Keybindings" }));
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
  });

  it("opens the drawer and focuses search from the search shortcut", async () => {
    observeWidth(390);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    await screen.findByRole("button", { name: "Open Settings navigation" });
    fireEvent.keyDown(document, { key: "f", metaKey: true });
    const search = await screen.findByRole("searchbox", { name: "Search settings" });
    expect(search).toHaveFocus();
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
  });

  it("reveals the nav row that keyboard focus reaches", async () => {
    observeWidth(390);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    fireEvent.click(await screen.findByRole("button", { name: "Open Settings navigation" }));
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    const last = within(nav).getByRole("link", { name: "Labs" });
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
