import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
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

  it("highlights Archive under Chat & Code when the archive section is open", async () => {
    render(<SettingsPage section="archive" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    const archive = within(nav).getByRole("link", { name: "Archive" });
    expect(archive).toHaveAttribute("href", "#/archive");
    expect(archive).toHaveAttribute("aria-current", "page");
    expect(within(nav).getAllByRole("link", { current: "page" })).toEqual([archive]);
  });
});

describe("the phone settings chip row (pb-k55-chips)", () => {
  it("reveals the chip that keyboard focus reaches, not only the open page", async () => {
    observeWidth(390);
    render(<SettingsPage section="general" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    const last = within(nav).getByRole("link", { name: "Account & usage" });
    vi.mocked(Element.prototype.scrollIntoView).mockClear();
    last.focus();
    // The browser scrolls a focused chip only when it is wholly outside the row; a chip the end of the row
    // cuts in half stays cut, so the row reveals the chip itself.
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledTimes(1);
    expect(Element.prototype.scrollIntoView).toHaveBeenLastCalledWith({ block: "nearest", inline: "nearest" });
  });

  it("shows the six groups and the current group’s pages without mixing in history", async () => {
    observeWidth(390);
    render(<SettingsPage section="chat" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getAllByRole("link").map(link => link.textContent)).toEqual([
      "General", "Chat & Code", "Projects", "Crew & automation", "Connections & access", "Account & usage",
    ]);
    expect(within(nav).getByRole("link", { name: "Chat & Code" })).toHaveAttribute("aria-current", "page");
    const details = screen.getByRole("navigation", { name: "Settings pages" });
    expect(within(details).getByRole("link", { name: "Chat" })).toHaveAttribute("aria-current", "page");
    expect(within(details).getByRole("link", { name: "Archive" })).toHaveAttribute("href", "#/archive");
    expect(within(details).queryByRole("link", { name: "Worktrees" })).toBeNull();
  });

  it("opens Providers from Connections & access and keeps the Connections deep link", async () => {
    observeWidth(390);
    render(<SettingsPage section="connections" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByRole("link", { name: "Connections & access" })).toHaveAttribute("href", "#/settings/providers");
    const pages = screen.getByRole("navigation", { name: "Settings pages" });
    const connections = within(pages).getByRole("link", { name: "Connections" });
    expect(connections).toHaveAttribute("href", "#/settings/connections");
    expect(connections).toHaveAttribute("aria-current", "page");
  });

  it("highlights Chat & Code and Archive for the archive section on a phone", async () => {
    observeWidth(390);
    render(<SettingsPage section="archive" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByRole("link", { name: "Chat & Code" })).toHaveAttribute("aria-current", "page");
    expect(within(nav).getByRole("link", { name: "General" })).not.toHaveAttribute("aria-current");
    const pages = screen.getByRole("navigation", { name: "Settings pages" });
    expect(within(pages).getByRole("link", { name: "Archive" })).toHaveAttribute("aria-current", "page");
  });

  it("aligns the chip strip + compact header with the back link at <= 640 px, and keeps the sidebar + breadcrumb from 641 px", async () => {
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
      unmount();
    }

    for (const width of [600, 640]) {
      setViewportWidth(width);
      observeWidth(width);
      expect(window.matchMedia("(max-width: 640px)").matches).toBe(true);
      const { unmount } = render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
      expect(await screen.findByRole("link", { name: "Back to Appearance" })).toBeVisible();
      expect(screen.queryByRole("navigation", { name: "Breadcrumb" })).toBeNull();
      expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
      unmount();
    }
  });
});
