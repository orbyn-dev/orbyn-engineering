import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LocalServer } from "../../../api/types";
import { ApiFailure } from "../../../api/client";
import { useUi } from "../../../product/state/ui";
import * as copyModule from "../../../product/ui/copyText";
import { viewportBounds } from "../../../ui/usePopover";
import * as api from "../api";
import { DetailsDismiss } from "./DetailsDismiss";
import { ServersRow } from "./DetailsRows";
import { needsCompactSubmenuHeading } from "./ServersMenu";

const originalInnerWidth = window.innerWidth;
const originalInnerHeight = window.innerHeight;
const originalOffsetWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
const originalOffsetHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
const originalShowInBrowser = useUi.getState().showInBrowser;
const originalPushToast = useUi.getState().pushToast;

const ready = <T,>(data: T) => ({ status: "ready" as const, data, error: null, refreshing: false, reload: vi.fn(() => Promise.resolve()) });
const FOUR_SERVERS: LocalServer[] = [41001, 41002, 41003, 41004].map((port, idx) => ({
  port,
  pid: port,
  process: "node",
  in_checkout: idx % 2 === 0,
}));
const FIVE_DIGIT_SERVERS: LocalServer[] = [65532, 65533, 65534, 65535].map((port, idx) => ({
  port,
  pid: port,
  process: "node",
  in_checkout: idx % 2 === 0,
}));

function setViewport(width: number, height: number, uiSize: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: height });
  document.documentElement.style.setProperty("zoom", uiSize === 16 ? "" : String(uiSize / 16));
}

interface MenuMockOptions {
  hostRect?: DOMRect;
  sizes?: Record<string, { width: number; height: number }>;
  entryScale?: number;
}

function mockServerMenuGeometry(options: DOMRect | MenuMockOptions = {}) {
  const { hostRect, sizes, entryScale = 1 } = options instanceof DOMRect ? { hostRect: options } : options;
  const sizeFor = (element: HTMLElement) => {
    const label = element.getAttribute("aria-label") ?? "";
    return sizes?.[label] ?? sizes?.default ?? { width: 160, height: 160 };
  };
  Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
    configurable: true,
    get() { return (this as HTMLElement).classList.contains("popup-menu") ? sizeFor(this as HTMLElement).width : 0; },
  });
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
    configurable: true,
    get() { return (this as HTMLElement).classList.contains("popup-menu") ? sizeFor(this as HTMLElement).height : 0; },
  });
  return vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const { scale } = viewportBounds();
    if (this.classList.contains("popup-menu")) {
      const { width, height } = sizeFor(this);
      return new DOMRect(
        Number.parseFloat(this.style.left || "0") * scale,
        Number.parseFloat(this.style.top || "0") * scale,
        width * scale * entryScale,
        height * scale * entryScale,
      );
    }
    const parentMenu = this.closest<HTMLElement>(".popup-menu");
    if (parentMenu && this.tagName === "BUTTON") {
      const r = parentMenu.getBoundingClientRect();
      return new DOMRect(r.left + 5 * scale, r.top + 36 * scale, r.width - 10 * scale, 30 * scale);
    }
    if (this.firstElementChild?.classList.contains("drow")) {
      return hostRect ?? new DOMRect(8, 40, window.innerWidth - 16, 40);
    }
    return new DOMRect(0, 0, 0, 0);
  });
}

const overlaps = (a: DOMRect, b: DOMRect) => a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useUi.setState({ showInBrowser: originalShowInBrowser, pushToast: originalPushToast } as never);
  setViewport(originalInnerWidth, originalInnerHeight, 16);
  if (originalOffsetWidth) Object.defineProperty(HTMLElement.prototype, "offsetWidth", originalOffsetWidth);
  else delete (HTMLElement.prototype as { offsetWidth?: number }).offsetWidth;
  if (originalOffsetHeight) Object.defineProperty(HTMLElement.prototype, "offsetHeight", originalOffsetHeight);
  else delete (HTMLElement.prototype as { offsetHeight?: number }).offsetHeight;
});

describe("ServersMenu", () => {
  it("flags narrow zoomed viewports for compact submenu headings while keeping wide desktop clean", () => {
    for (const [w, ui, expected] of [
      [320, 14, false],
      [320, 16, true],
      [320, 18, true],
      [320, 20, true],
      [390, 18, false],
      [390, 20, true],
      [1400, 16, false],
      [1400, 20, false],
    ] as const) {
      setViewport(w, 720, ui);
      expect(needsCompactSubmenuHeading()).toBe(expected);
    }
  });

  it.each([
    { width: 320, uiSize: 14, expectOverlap: false },
    { width: 320, uiSize: 16, expectOverlap: true },
    { width: 320, uiSize: 18, expectOverlap: true },
    { width: 320, uiSize: 20, expectOverlap: true },
    { width: 390, uiSize: 18, expectOverlap: false },
    { width: 390, uiSize: 20, expectOverlap: true },
    { width: 1400, uiSize: 16, expectOverlap: false },
    { width: 1400, uiSize: 20, expectOverlap: false },
  ])("handles all 4 server submenus at $width px UI $uiSize (overlap=$expectOverlap)", ({ width, uiSize, expectOverlap }) => {
    setViewport(width, 720, uiSize);
    mockServerMenuGeometry();
    const margin = 8 * viewportBounds().scale;

    render(<ServersRow threadId="t-done" servers={ready(FOUR_SERVERS)} />);
    const rowButton = screen.getByRole("button", { name: /Local servers/ });
    rowButton.focus();
    fireEvent.click(rowButton);

    const parentMenu = screen.getByRole("menu", { name: "Local servers" });
    const parentRect = parentMenu.getBoundingClientRect();

    for (const [index, entry] of FOUR_SERVERS.entries()) {
      const address = `localhost:${entry.port}`;
      const item = within(parentMenu).getByRole("menuitem", { name: address });
      expect(item).toHaveFocus();

      fireEvent.keyDown(item, { key: "ArrowRight" });
      const submenu = screen.getByRole("menu", { name: address });
      const subRect = submenu.getBoundingClientRect();

      expect(overlaps(subRect, parentRect)).toBe(expectOverlap);
      expect(subRect.left).toBeGreaterThanOrEqual(margin - 0.01);
      expect(subRect.right).toBeLessThanOrEqual(width - margin + 0.01);
      expect(subRect.top).toBeGreaterThanOrEqual(margin - 0.01);
      expect(subRect.bottom).toBeLessThanOrEqual(720 - margin + 0.01);

      const heading = submenu.querySelector(".menu-heading");
      if (expectOverlap) {
        expect(heading).toHaveAttribute("role", "presentation");
        expect(heading).toHaveTextContent(address);
      } else {
        expect(heading).toBeNull();
      }

      const actions = within(submenu).getAllByRole("menuitem");
      expect(actions.map((action) => action.textContent)).toEqual(entry.in_checkout ? ["Open", "Copy", "Stop"] : ["Open", "Copy"]);
      expect(actions[0]).toHaveFocus();

      fireEvent.keyDown(actions[0]!, { key: index % 2 === 0 ? "ArrowLeft" : "Escape" });
      expect(screen.queryByRole("menu", { name: address })).toBeNull();
      expect(item).toHaveFocus();
      if (index < FOUR_SERVERS.length - 1) fireEvent.keyDown(item, { key: "ArrowDown" });
    }

    fireEvent.keyDown(within(parentMenu).getByRole("menuitem", { name: "localhost:41004" }), { key: "Escape" });
    expect(screen.queryByRole("menu", { name: "Local servers" })).toBeNull();
    expect(rowButton).toHaveFocus();
  });

  it("keeps visible heading and Stop/Copy/Open targets aligned on the exact server at 320px UI 20", async () => {
    setViewport(320, 720, 20);
    mockServerMenuGeometry();
    const showInBrowser = vi.fn();
    const dismiss = vi.fn();
    useUi.setState({ showInBrowser } as never);
    const copySpy = vi.spyOn(copyModule, "copyText").mockResolvedValue(undefined);
    const stopSpy = vi.spyOn(api, "stopThreadServer").mockResolvedValue(undefined);
    const servers = ready(FOUR_SERVERS);

    render(<DetailsDismiss.Provider value={dismiss}><ServersRow threadId="t-done" servers={servers} /></DetailsDismiss.Provider>);

    const openSubmenu = (addr: string) => {
      fireEvent.click(screen.getByRole("button", { name: /Local servers/ }));
      fireEvent.click(screen.getByRole("menuitem", { name: addr }));
      const submenu = screen.getByRole("menu", { name: addr });
      expect(submenu.querySelector(".menu-heading")).toHaveTextContent(addr);
      return submenu;
    };

    const stopSub = openSubmenu("localhost:41003");
    await act(async () => { fireEvent.click(within(stopSub).getByRole("menuitem", { name: "Stop" })); });
    expect(stopSpy).toHaveBeenCalledWith("t-done", 41003);
    expect(servers.reload).toHaveBeenCalledOnce();

    const copySub = openSubmenu("localhost:41002");
    expect(within(copySub).queryByRole("menuitem", { name: "Stop" })).toBeNull();
    fireEvent.click(within(copySub).getByRole("menuitem", { name: "Copy" }));
    expect(copySpy).toHaveBeenCalledWith("localhost:41002", "Copied address");

    fireEvent.click(within(openSubmenu("localhost:41001")).getByRole("menuitem", { name: "Open" }));
    expect(showInBrowser).toHaveBeenCalledWith("http://localhost:41001");
    expect(dismiss).toHaveBeenCalledOnce();
  });

  it("shows the compact heading when a mid-screen parent menu leaves no side-by-side room", () => {
    setViewport(400, 720, 16);
    mockServerMenuGeometry(new DOMRect(8, 40, 104, 40));
    render(<ServersRow threadId="t-done" servers={ready(FOUR_SERVERS)} />);
    fireEvent.click(screen.getByRole("button", { name: /Local servers/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "localhost:41001" }));
    expect(screen.getByRole("menu", { name: "localhost:41001" }).querySelector(".menu-heading")).toHaveTextContent("localhost:41001");
  });

  it("keeps right-opening desktop submenus non-compact when clear of the parent content bounds", () => {
    setViewport(1400, 720, 16);
    mockServerMenuGeometry(new DOMRect(8, 40, 200, 40));
    render(<ServersRow threadId="t-done" servers={ready(FOUR_SERVERS)} />);

    fireEvent.click(screen.getByRole("button", { name: /Local servers/ }));
    const parentMenu = screen.getByRole("menu", { name: "Local servers" });
    const parentRect = parentMenu.getBoundingClientRect();
    const firstItem = within(parentMenu).getByRole("menuitem", { name: "localhost:41001" });

    fireEvent.keyDown(firstItem, { key: "ArrowRight" });
    const submenu = screen.getByRole("menu", { name: "localhost:41001" });
    const subRect = submenu.getBoundingClientRect();

    // Right-opening submenu sits 4px right of the 5px-padded menuitem (`parentRect.right - 1`).
    expect(subRect.left).toBeGreaterThanOrEqual(parentRect.right - 5);
    expect(subRect.right).toBeLessThanOrEqual(1400 - 8 + 0.01);
    expect(submenu.querySelector(".menu-heading")).toBeNull();
  });

  it("falls back to compact for wider 5-digit port menus when side-by-side cannot fit, even on entry scale", () => {
    setViewport(360, 720, 16);
    expect(needsCompactSubmenuHeading()).toBe(false);
    mockServerMenuGeometry({
      sizes: {
        "Local servers": { width: 190, height: 160 },
        default: { width: 160, height: 160 },
      },
    });
    render(<ServersRow threadId="t-done" servers={ready(FIVE_DIGIT_SERVERS)} />);
    fireEvent.click(screen.getByRole("button", { name: /Local servers/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "localhost:65535" }));
    expect(screen.getByRole("menu", { name: "localhost:65535" }).querySelector(".menu-heading")).toHaveTextContent("localhost:65535");

    cleanup();
    vi.restoreAllMocks();
    setViewport(391, 720, 16);
    mockServerMenuGeometry({
      hostRect: new DOMRect(8, 40, 12, 40),
      sizes: {
        "Local servers": { width: 190, height: 160 },
        default: { width: 160, height: 160 },
      },
      entryScale: 0.98,
    });
    render(<ServersRow threadId="t-done" servers={ready(FIVE_DIGIT_SERVERS)} />);
    fireEvent.click(screen.getByRole("button", { name: /Local servers/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "localhost:65535" }));
    expect(screen.getByRole("menu", { name: "localhost:65535" }).querySelector(".menu-heading")).toHaveTextContent("localhost:65535");
  });

  it("shows error feedback via onError when Stop rejects", async () => {
    setViewport(1400, 720, 16);
    mockServerMenuGeometry();
    const pushToast = vi.fn();
    useUi.setState({ pushToast } as never);
    const stopSpy = vi.spyOn(api, "stopThreadServer").mockRejectedValue(new ApiFailure("forbidden", "Process refused.", 403));
    const servers = ready(FOUR_SERVERS);

    render(<ServersRow threadId="t-done" servers={servers} />);
    fireEvent.click(screen.getByRole("button", { name: /Local servers/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "localhost:41003" }));
    const stopSub = screen.getByRole("menu", { name: "localhost:41003" });

    await act(async () => {
      fireEvent.click(within(stopSub).getByRole("menuitem", { name: "Stop" }));
    });

    expect(stopSpy).toHaveBeenCalledWith("t-done", 41003);
    expect(servers.reload).not.toHaveBeenCalled();
    expect(pushToast).toHaveBeenCalledWith("Couldn\u2019t stop it. Process refused.");
  });

  it("supports Enter to open submenus, ArrowUp wrapping, and Tab/Shift+Tab dismissal", async () => {
    setViewport(1400, 720, 16);
    mockServerMenuGeometry();
    const user = userEvent.setup();

    render(
      <>
        <button type="button">Before</button>
        <ServersRow threadId="t-done" servers={ready(FOUR_SERVERS)} />
        <button type="button">After</button>
      </>,
    );

    const before = screen.getByRole("button", { name: "Before" });
    const rowButton = screen.getByRole("button", { name: /Local servers/ });
    const after = screen.getByRole("button", { name: "After" });

    rowButton.focus();
    fireEvent.click(rowButton);
    const parentMenu = screen.getByRole("menu", { name: "Local servers" });
    const firstItem = within(parentMenu).getByRole("menuitem", { name: "localhost:41001" });
    const lastItem = within(parentMenu).getByRole("menuitem", { name: "localhost:41004" });
    expect(firstItem).toHaveFocus();

    fireEvent.keyDown(firstItem, { key: "ArrowUp" });
    expect(lastItem).toHaveFocus();
    fireEvent.keyDown(lastItem, { key: "ArrowDown" });
    expect(firstItem).toHaveFocus();

    await user.keyboard("{Enter}");
    const submenu = screen.getByRole("menu", { name: "localhost:41001" });
    const openAction = within(submenu).getByRole("menuitem", { name: "Open" });
    const stopAction = within(submenu).getByRole("menuitem", { name: "Stop" });
    expect(openAction).toHaveFocus();

    fireEvent.keyDown(openAction, { key: "ArrowUp" });
    expect(stopAction).toHaveFocus();

    fireEvent.keyDown(stopAction, { key: "Tab" });
    expect(screen.queryByRole("menu", { name: "localhost:41001" })).toBeNull();
    expect(screen.queryByRole("menu", { name: "Local servers" })).toBeNull();
    expect(after).toHaveFocus();

    rowButton.focus();
    fireEvent.click(rowButton);
    const reopenedFirst = within(screen.getByRole("menu", { name: "Local servers" })).getByRole("menuitem", { name: "localhost:41001" });
    fireEvent.keyDown(reopenedFirst, { key: "Tab", shiftKey: true });
    expect(screen.queryByRole("menu", { name: "Local servers" })).toBeNull();
    expect(before).toHaveFocus();
  });
});
