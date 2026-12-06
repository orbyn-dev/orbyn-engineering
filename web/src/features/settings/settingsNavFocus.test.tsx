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
    const last = within(nav).getByRole("link", { name: "Archive" });
    vi.mocked(Element.prototype.scrollIntoView).mockClear();
    last.focus();
    // The browser scrolls a focused chip only when it is wholly outside the row; a chip the end of the row
    // cuts in half stays cut, so the row reveals the chip itself.
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledTimes(1);
    expect(Element.prototype.scrollIntoView).toHaveBeenLastCalledWith({ block: "nearest", inline: "nearest" });
  });

  it("aligns the chip strip + compact header with the back link at <= 599 px, and keeps the sidebar + breadcrumb at 600 and 640 px", async () => {
    const pages = readCss("styles/pages.css");
    const settings = readCss("features/settings/settingsDesign.css");
    expect(pages).toContain("@media (max-width: 599px)");
    expect(pages).not.toMatch(/@media\s*\(max-width:\s*640px\)/);
    expect(settings).not.toMatch(/@media\s*\(max-width:\s*640px\)/);

    for (const width of [600, 640]) {
      setViewportWidth(width);
      observeWidth(width);
      expect(window.matchMedia("(max-width: 599px)").matches).toBe(false);
      const { unmount } = render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
      const crumbs = await screen.findByRole("navigation", { name: "Breadcrumb" });
      expect(within(crumbs).getByRole("link", { name: "Settings" })).toBeVisible();
      expect(within(crumbs).getByRole("link", { name: "Appearance" })).toBeVisible();
      expect(within(crumbs).getByText("Theme editor")).toHaveAttribute("aria-current", "page");
      expect(screen.queryByRole("link", { name: /^Back to/ })).toBeNull();
      expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
      unmount();
    }

    setViewportWidth(599);
    observeWidth(599);
    expect(window.matchMedia("(max-width: 599px)").matches).toBe(true);
    render(<SettingsPage section="appearance" sub="theme-editor" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "Back to Appearance" })).toBeVisible();
    expect(screen.queryByRole("navigation", { name: "Breadcrumb" })).toBeNull();
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeVisible();
  });
});
