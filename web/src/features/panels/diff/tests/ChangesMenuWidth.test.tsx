import { readFileSync } from "node:fs";
import path from "node:path";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { viewportBounds } from "../../../../ui/usePopover";
import { ChangesHeader, MenuButton } from "../ChangesHeader";
import { DiffPanel } from "../DiffPanel";
import { availableMenuWidth, clampMenuWidth, pickerWidth } from "../sections/DiffHelpers";
import { createFakeDiffServer, REDIRECT, TEST, type FakeDiffServer } from "../support/fakeDiffServer";

const originalInnerWidth = window.innerWidth;
const originalInnerHeight = window.innerHeight;
const originalOffsetWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
const originalOffsetHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");

let activeServer: FakeDiffServer | null = null;
type UiSize = 14 | 16 | 18 | 20;

function setViewport(width: number, uiSize: UiSize) {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: 844 });
  document.documentElement.style.setProperty("zoom", uiSize === 16 ? "" : String(uiSize / 16));
}

function mockZoomedDiffGeometry(panelWidth: number) {
  Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
    configurable: true,
    get() {
      const el = this as HTMLElement;
      if (!el.classList.contains("popup-menu")) return 0;
      const minW = Number.parseFloat(el.style.minWidth || "160");
      const capRaw = document.documentElement.style.getPropertyValue("--changes-menu-max-w");
      const cap = capRaw ? Number.parseFloat(capRaw) : window.innerWidth - 16;
      const label = el.getAttribute("aria-label") ?? "";
      const isCompact = label === "Compare" || label === "Scope" || label === "View options";
      const effectiveCap = isCompact ? Math.min(320, cap) : cap;
      const intrinsicW = 420;
      return Math.max(minW, Math.min(intrinsicW, effectiveCap));
    },
  });
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
    configurable: true,
    get() {
      return (this as HTMLElement).classList.contains("popup-menu") ? 180 : 0;
    },
  });
  return vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const { scale } = viewportBounds();
    if (this.classList.contains("popup-menu")) {
      const left = Number.parseFloat(this.style.left || "0") * scale;
      const top = Number.parseFloat(this.style.top || "0") * scale;
      return new DOMRect(left, top, this.offsetWidth * scale, this.offsetHeight * scale);
    }
    if (this.classList.contains("x2-pbody")) return new DOMRect(0, 0, panelWidth, 600);
    if (this.classList.contains("ch2")) return new DOMRect(0, 0, panelWidth, 56 * scale);
    if (this.classList.contains("pair")) return new DOMRect(10 * scale, 30 * scale, 180 * scale, 26 * scale);
    if (this.classList.contains("scope")) return new DOMRect(10 * scale, 3 * scale, 90 * scale, 26 * scale);
    if (this.getAttribute("aria-label") === "View options") {
      return new DOMRect(Math.max(8 * scale, panelWidth - 44 * scale), 3 * scale, 26 * scale, 26 * scale);
    }
    return new DOMRect(0, 0, 0, 0);
  });
}

function setupPanel(viewportWidth: number, uiSize: UiSize) {
  setViewport(viewportWidth, uiSize);
  mockZoomedDiffGeometry(viewportWidth);
  const server = createFakeDiffServer();
  activeServer = server;
  server.setDiff([REDIRECT, TEST]);
  useWorkspace.setState({
    threads: { t: { id: "t", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never },
  });
  return server;
}

function expectMenuWithinViewport(menu: HTMLElement, viewportWidth: number, uiSize: UiSize, expectedMinWidth?: number) {
  const scale = uiSize / 16;
  const rect = menu.getBoundingClientRect();
  expect(menu.style.minWidth).toBe(expectedMinWidth === undefined ? "" : `${expectedMinWidth}px`);
  expect(rect.left).toBeGreaterThanOrEqual(8 * scale - 0.5);
  expect(rect.right).toBeLessThanOrEqual(viewportWidth - 8 * scale + 0.5);
}

afterEach(() => {
  cleanup();
  activeServer?.restore();
  activeServer = null;
  vi.restoreAllMocks();
  setViewport(originalInnerWidth, 16);
  Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: originalInnerHeight });
  document.documentElement.style.removeProperty("--changes-menu-max-w");
  useUi.getState().setPrefs({ diffLayout: "stacked" });
  if (originalOffsetWidth) Object.defineProperty(HTMLElement.prototype, "offsetWidth", originalOffsetWidth);
  else delete (HTMLElement.prototype as { offsetWidth?: number }).offsetWidth;
  if (originalOffsetHeight) Object.defineProperty(HTMLElement.prototype, "offsetHeight", originalOffsetHeight);
  else delete (HTMLElement.prototype as { offsetHeight?: number }).offsetHeight;
});

describe("UX-605: Changes comparison menu widths under zoom", () => {
  it("computes local scaled widths across 320px/390px/1400px and UI sizes 14/16/18/20", () => {
    setViewport(320, 14);
    expect(document.documentElement.style.getPropertyValue("zoom")).toBe("0.875");
    expect([availableMenuWidth(), pickerWidth("turn"), pickerWidth("commit"), clampMenuWidth(260)]).toEqual([349, 330, 349, 260]);
    setViewport(320, 16);
    expect([availableMenuWidth(), pickerWidth("turn"), pickerWidth("commit"), clampMenuWidth(260)]).toEqual([304, 304, 304, 260]);
    setViewport(320, 18);
    expect([availableMenuWidth(), pickerWidth("turn"), pickerWidth("commit"), clampMenuWidth(260)]).toEqual([268, 268, 268, 260]);
    setViewport(320, 20);
    expect([availableMenuWidth(), pickerWidth("turn"), pickerWidth("commit"), clampMenuWidth(260)]).toEqual([240, 240, 240, 240]);
    setViewport(390, 18);
    expect([availableMenuWidth(), pickerWidth("turn"), pickerWidth("commit"), clampMenuWidth(260)]).toEqual([330, 330, 330, 260]);
    setViewport(390, 20);
    expect([availableMenuWidth(), pickerWidth("turn"), pickerWidth("commit"), clampMenuWidth(260)]).toEqual([296, 296, 296, 260]);
    setViewport(1400, 16);
    expect([availableMenuWidth(), pickerWidth("turn"), pickerWidth("commit"), clampMenuWidth(260)]).toEqual([1384, 330, 380, 260]);
    setViewport(1400, 20);
    expect([availableMenuWidth(), pickerWidth("turn"), pickerWidth("commit"), clampMenuWidth(260)]).toEqual([1104, 330, 380, 260]);
  });

  it.each([
    [320, 14, 330, 349],
    [320, 18, 268, 268],
    [320, 20, 240, 240],
    [390, 20, 296, 296],
    [1400, 16, 330, 1384],
  ] as const)("keeps Turn picker inside %ipx viewport at UI size %i on auto-open, Escape, reopen and keyboard selection", async (vp, size, expectedMin, expectedCap) => {
    const user = userEvent.setup();
    const server = setupPanel(vp, size).setCheckpoints([
      { run_id: "r1", start: "s1", end: "e1", created_at: "2026-11-12T14:12:00" },
      { run_id: "r2", start: "s2", end: "e2", created_at: "2026-11-12T14:31:00" },
    ]);
    render(<DiffPanel threadId="t" />);
    await user.click(await screen.findByRole("button", { name: "Scope: Working tree" }));
    await user.click(await screen.findByRole("menuitem", { name: "Turn" }));

    const autoMenu = await screen.findByRole("menu", { name: "Turn" });
    expectMenuWithinViewport(autoMenu, vp, size, expectedMin);
    expect(document.documentElement.style.getPropertyValue("--changes-menu-max-w")).toBe(`${expectedCap}px`);
    await waitFor(() => expect(within(autoMenu).getAllByRole("menuitem")[0]).toHaveTextContent(/2 files/));

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Turn" })).toBeNull());
    await waitFor(() => expect(document.documentElement.style.getPropertyValue("--changes-menu-max-w")).toBe(""));

    await user.click(screen.getByRole("button", { name: "Compare turn 1 to turn 2" }));
    const reopened = await screen.findByRole("menu", { name: "Turn" });
    expectMenuWithinViewport(reopened, vp, size, expectedMin);
    await user.keyboard("{ArrowDown}{Enter}");
    await waitFor(() => expect(server.diffCalls).toContainEqual(expect.objectContaining({ scopeQuery: "turn&run=r1" })));
  });

  it.each([
    [320, 14, 349, 349],
    [320, 18, 268, 268],
    [320, 20, 240, 240],
    [390, 18, 330, 330],
    [390, 20, 296, 296],
    [1400, 16, 380, 1384],
  ] as const)("keeps Commit picker inside %ipx viewport at UI size %i with author initials, date, Escape and keyboard pick", async (vp, size, expectedMin, expectedCap) => {
    const user = userEvent.setup();
    const firstSha = "a3f9c21".padEnd(40, "0");
    const secondSha = "7be0d44".padEnd(40, "0");
    const server = setupPanel(vp, size).setCommits([
      { sha: firstSha, author: "Jo Smith", date: new Date().toISOString(), subject: "Use next for the redirect and keep query params intact" },
      { sha: secondSha, author: "Mia Kay", date: new Date(Date.now() - 86_400_000).toISOString(), subject: "Add tests for inside() edge cases" },
    ]);
    render(<DiffPanel threadId="t" />);
    await user.click(await screen.findByRole("button", { name: "Scope: Working tree" }));
    await user.click(await screen.findByRole("menuitem", { name: "Commit" }));

    const autoMenu = await screen.findByRole("menu", { name: "Commit" });
    expectMenuWithinViewport(autoMenu, vp, size, expectedMin);
    expect(document.documentElement.style.getPropertyValue("--changes-menu-max-w")).toBe(`${expectedCap}px`);
    const rows = within(autoMenu).getAllByRole("menuitem");
    expect(rows[0]?.querySelector(".pk-who")).toHaveTextContent("JS");
    expect(rows[0]?.querySelector(".pk-when")?.textContent).not.toBe("");

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Commit" })).toBeNull());

    await user.click(screen.getByRole("button", { name: "Compare a3f9c21^ to a3f9c21" }));
    const reopened = await screen.findByRole("menu", { name: "Commit" });
    expectMenuWithinViewport(reopened, vp, size, expectedMin);
    await user.keyboard("{ArrowDown}{Enter}");
    await waitFor(() => expect(server.diffCalls).toContainEqual(expect.objectContaining({ scopeQuery: `commit&sha=${secondSha}` })));
  });

  it.each([
    [320, 14, 260, 349],
    [320, 18, 260, 268],
    [320, 20, 240, 240],
    [390, 20, 260, 296],
    [1400, 16, 260, 1384],
  ] as const)("keeps Branch compare menu inside %ipx viewport at UI size %i with keyboard nav and Escape", async (vp, size, expectedMin, expectedCap) => {
    const user = userEvent.setup();
    const server = setupPanel(vp, size);
    render(<DiffPanel threadId="t" />);
    await user.click(await screen.findByRole("button", { name: "Scope: Working tree" }));
    await user.click(await screen.findByRole("menuitem", { name: "Branch" }));
    await user.click(await screen.findByRole("button", { name: "Compare main to fix/login" }));

    const menu = await screen.findByRole("menu", { name: "Compare" });
    expectMenuWithinViewport(menu, vp, size, expectedMin);
    expect(document.documentElement.style.getPropertyValue("--changes-menu-max-w")).toBe(`${expectedCap}px`);
    await user.keyboard("{ArrowDown}{Enter}");
    await waitFor(() => expect(server.diffCalls).toContainEqual(expect.objectContaining({ scopeQuery: "branch&base=develop" })));

    await user.click(screen.getByRole("button", { name: "Compare develop to fix/login" }));
    await screen.findByRole("menu", { name: "Compare" });
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Compare" })).toBeNull());
  });

  it.each([
    [320, 14, 349],
    [320, 20, 240],
    [1400, 16, 1384],
  ] as const)("keeps Scope and View options menus inside %ipx viewport at UI size %i", async (vp, size, expectedCap) => {
    const user = userEvent.setup();
    setupPanel(vp, size);
    render(<DiffPanel threadId="t" />);

    await user.click(await screen.findByRole("button", { name: "Scope: Working tree" }));
    const scopeMenu = await screen.findByRole("menu", { name: "Scope" });
    expectMenuWithinViewport(scopeMenu, vp, size);
    expect(document.documentElement.style.getPropertyValue("--changes-menu-max-w")).toBe(`${expectedCap}px`);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Scope" })).toBeNull());

    await user.click(screen.getByRole("button", { name: "View options" }));
    const viewMenu = await screen.findByRole("menu", { name: "View options" });
    expectMenuWithinViewport(viewMenu, vp, size, Math.min(220, expectedCap));
    expect(document.documentElement.style.getPropertyValue("--changes-menu-max-w")).toBe(`${expectedCap}px`);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "View options" })).toBeNull());
  });

  it("recomputes end-aligned menu x from live viewport bounds inside onClick without re-render", async () => {
    const user = userEvent.setup();
    setViewport(320, 20);
    Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
      configurable: true,
      get() {
        return (this as HTMLElement).classList.contains("popup-menu") ? 260 : 0;
      },
    });
    Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
      configurable: true,
      get() {
        return (this as HTMLElement).classList.contains("popup-menu") ? 120 : 0;
      },
    });
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("popup-menu")) {
        return new DOMRect(Number.parseFloat(this.style.left || "0"), Number.parseFloat(this.style.top || "0"), 260, 120);
      }
      if (this.getAttribute("aria-label") === "LiveAlignTrigger") {
        return new DOMRect(1354, 3, 26, 26);
      }
      return new DOMRect(0, 0, 0, 0);
    });

    render(
      <MenuButton items={[{ label: "Option" }]} menuLabel="LiveAlign" width={260} align="end">
        {(props) => <button type="button" aria-label="LiveAlignTrigger" {...props}>Open</button>}
      </MenuButton>,
    );

    // Widen viewport without re-rendering MenuButton; onClick must clamp against 1400 (260px), not stale 320/20 (240px).
    setViewport(1400, 16);
    await user.click(screen.getByRole("button", { name: "LiveAlignTrigger" }));
    const menu = await screen.findByRole("menu", { name: "LiveAlign" });
    expect(menu.style.left).toBe("1120px");
  });

  it("handles disabled and unavailable comparisons without opening stale menus", async () => {
    const user = userEvent.setup();
    setupPanel(320, 20);
    render(<DiffPanel threadId="t" />);
    await user.click(await screen.findByRole("button", { name: "Scope: Working tree" }));
    await user.click(await screen.findByRole("menuitem", { name: "Turn" }));
    expect(screen.queryByRole("menu", { name: "Turn" })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Compare / })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Scope: Turn" }));
    await user.click(await screen.findByRole("menuitem", { name: "Commit" }));
    expect(screen.queryByRole("menu", { name: "Commit" })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Compare / })).toBeNull();

    cleanup();
    const onOpen = vi.fn();
    render(
      <>
        <ChangesHeader
          source="worktree"
          onSource={vi.fn()}
          total={null}
          wide={false}
          pair={{ base: "main", head: "fix/login", bases: ["main"], enabled: false, onBase: vi.fn() }}
          refreshing={false}
          onRefresh={vi.fn()}
        />
        <MenuButton items={[{ label: "main", onSelect: onOpen }]} menuLabel="DisabledCompare" width={260} disabled>
          {(props) => <button type="button" {...props}>Locked compare</button>}
        </MenuButton>
      </>,
    );
    expect(screen.queryByRole("button", { name: "Compare main to fix/login" })).toBeNull();
    const locked = screen.getByRole("button", { name: "Locked compare" });
    expect(locked).toHaveAttribute("aria-disabled", "true");
    await user.click(locked);
    expect(screen.queryByRole("menu", { name: "DisabledCompare" })).toBeNull();
    expect(onOpen).not.toHaveBeenCalled();
  });

  it("caps comparison menu max-width via --changes-menu-max-w and wraps/truncates row content without clipping", () => {
    const css = readFileSync(path.resolve(__dirname, "../styles/changes-actions.css"), "utf8");
    expect(css).toMatch(/\.popup-menu\[aria-label="Turn"\],\s*\.popup-menu\[aria-label="Commit"\]\s*\{[^}]*max-width:\s*var\(--changes-menu-max-w,\s*calc\(100vw - 16px\)\);/s);
    expect(css).toMatch(/\.popup-menu\[aria-label="Compare"\][^{]*\{[^}]*max-width:\s*min\(320px,\s*var\(--changes-menu-max-w,\s*calc\(100vw - 16px\)\)\);/s);
    expect(css).toMatch(/\.popup-menu\[aria-label="Turn"\]\s+button\s*\{[^}]*flex-wrap:\s*wrap;/s);
    expect(css).toMatch(/\.popup-menu\[aria-label="Commit"\]\s+button\s*\{[^}]*min-width:\s*0;\s*max-width:\s*100%;/s);
    expect(css).toMatch(/\.popup-menu\[aria-label="Commit"\]\s+\.menu-heading\s*\{[^}]*overflow-wrap:\s*anywhere;/s);
    expect(css).toMatch(/\.popup-menu\[aria-label="Compare"\]\s+button\s*>\s*span\s*\{[^}]*text-overflow:\s*ellipsis;/s);
  });
});
