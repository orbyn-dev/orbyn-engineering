import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { SettingsPage } from "./SettingsPage";

beforeEach(() => {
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

describe("the phone settings chip row (pb-k55-chips)", () => {
  it("reveals the chip that keyboard focus reaches, not only the open page", async () => {
    render(<SettingsPage section="general" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    const last = within(nav).getByRole("link", { name: "Labs" });
    vi.mocked(Element.prototype.scrollIntoView).mockClear();
    last.focus();
    // The browser scrolls a focused chip only when it is wholly outside the row; a chip the end of the row
    // cuts in half stays cut, so the row reveals the chip itself.
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledTimes(1);
    expect(Element.prototype.scrollIntoView).toHaveBeenLastCalledWith({ block: "nearest", inline: "nearest" });
  });

  it("shows every available destination once without a navigation disclosure", async () => {
    render(<SettingsPage section="archive" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).queryByRole("button", { name: "Advanced" })).toBeNull();
    expect(within(nav).getAllByRole("group").map((group) => group.getAttribute("aria-label"))).toEqual([
      "App & account", "Chat & history", "Projects & code review", "Agents & automation", "Connections & access", "Maintenance & experiments",
    ]);
    const links = within(nav).getAllByRole("link").map((link) => link.textContent);
    expect(new Set(links).size).toBe(links.length);
    expect(links.filter((label) => label !== "Account" && label !== "Crew")).toEqual([
      "General", "Appearance", "Keybindings", "About", "Chat", "Threads", "Archive", "Projects", "Source control",
      "Diffs & pull requests", "Worktrees", "Providers", "Scheduled tasks", "Connections", "Tools and connectors",
      "Browser", "Secrets", "Maintenance", "Labs",
    ]);
    expect(within(nav).getByRole("link", { name: "Archive" })).toHaveAttribute("aria-current", "page");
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
