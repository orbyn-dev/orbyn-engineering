import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Menu, type MenuItem } from "../Menu";
import { viewportBounds } from "../usePopover";

const originalInnerWidth = window.innerWidth;
const originalInnerHeight = window.innerHeight;
const originalOffsetWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
const originalOffsetHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");

function setViewport(width: number, height: number, zoom = "") {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: height });
  document.documentElement.style.setProperty("zoom", zoom);
}

/**
 * Mirrors browser geometry under root CSS `zoom`:
 * `offsetWidth`/`offsetHeight` stay in local CSS px, while `getBoundingClientRect()`
 * scales `style.left`, `style.top`, width, and height by the active root `zoom`.
 */
function mockZoomedMenuGeometry(sizes: Record<string, { width: number; height: number }>) {
  const sizeFor = (element: HTMLElement) => {
    const label = element.getAttribute("aria-label") ?? "";
    return sizes[label] ?? sizes.default ?? { width: 200, height: 180 };
  };
  Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
    configurable: true,
    get() {
      return (this as HTMLElement).classList.contains("popup-menu") ? sizeFor(this as HTMLElement).width : 0;
    },
  });
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
    configurable: true,
    get() {
      return (this as HTMLElement).classList.contains("popup-menu") ? sizeFor(this as HTMLElement).height : 0;
    },
  });
  return vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const { scale } = viewportBounds();
    if (this.classList.contains("popup-menu")) {
      const { width, height } = sizeFor(this);
      const left = Number.parseFloat(this.style.left || "0") * scale;
      const top = Number.parseFloat(this.style.top || "0") * scale;
      return new DOMRect(left, top, width * scale, height * scale);
    }
    const parentMenu = this.closest<HTMLElement>(".popup-menu");
    if (parentMenu && this.tagName === "BUTTON") {
      const parentRect = parentMenu.getBoundingClientRect();
      return new DOMRect(parentRect.left + 5 * scale, parentRect.top + 36 * scale, parentRect.width - 10 * scale, 30 * scale);
    }
    return new DOMRect(0, 0, 0, 0);
  });
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  setViewport(originalInnerWidth, originalInnerHeight, "");
  if (originalOffsetWidth) Object.defineProperty(HTMLElement.prototype, "offsetWidth", originalOffsetWidth);
  else delete (HTMLElement.prototype as { offsetWidth?: number }).offsetWidth;
  if (originalOffsetHeight) Object.defineProperty(HTMLElement.prototype, "offsetHeight", originalOffsetHeight);
  else delete (HTMLElement.prototype as { offsetHeight?: number }).offsetHeight;
});

describe("viewportBounds", () => {
  it("normalizes numeric, percentage, and unset root zoom into local viewport bounds", () => {
    setViewport(900, 800, "");
    expect(viewportBounds()).toEqual({ scale: 1, width: 900, height: 800 });

    setViewport(900, 800, "1.25");
    expect(viewportBounds()).toEqual({ scale: 1.25, width: 720, height: 640 });

    setViewport(900, 800, "150%");
    expect(viewportBounds()).toEqual({ scale: 1.5, width: 600, height: 800 / 1.5 });
  });
});

describe("Menu scaled viewport clamping", () => {
  it.each([0.85, 1, 1.25, 1.5])(
    "keeps root menus inside the visible viewport at %sx zoom",
    (scale) => {
      setViewport(899, 844, scale === 1 ? "" : String(scale));
      mockZoomedMenuGeometry({ default: { width: 200, height: 180 } });

      const items: MenuItem[] = [
        { label: "Table view", onSelect: vi.fn() },
        { label: "Compact rows", onSelect: vi.fn() },
      ];
      render(<Menu x={736} y={784} label="Review options" items={items} onClose={vi.fn()} />);

      const menu = screen.getByRole("menu", { name: "Review options" });
      const rect = menu.getBoundingClientRect();
      const margin = 8 * scale;

      expect(rect.left).toBeGreaterThanOrEqual(margin - 0.01);
      expect(rect.right).toBeLessThanOrEqual(899 - margin + 0.01);
      expect(rect.top).toBeGreaterThanOrEqual(margin - 0.01);
      expect(rect.bottom).toBeLessThanOrEqual(844 - margin + 0.01);
    },
  );

  it.each([1.25, 1.5])(
    "flips and clamps submenus within scaled viewport bounds at %sx zoom",
    (scale) => {
      setViewport(899, 844, String(scale));
      mockZoomedMenuGeometry({
        "Sidebar display options": { width: 220, height: 200 },
        "Sort threads": { width: 200, height: 220 },
      });

      const onSelect = vi.fn();
      const items: MenuItem[] = [
        {
          label: "Sort threads",
          children: [
            { label: "Updated", onSelect },
            { label: "Created", onSelect: vi.fn() },
          ],
        },
      ];

      render(<Menu x={700} y={760} label="Sidebar display options" items={items} onClose={vi.fn()} />);
      const parent = screen.getByRole("menu", { name: "Sidebar display options" });
      fireEvent.click(screen.getByRole("menuitem", { name: "Sort threads" }));

      const submenu = screen.getByRole("menu", { name: "Sort threads" });
      const parentRect = parent.getBoundingClientRect();
      const subRect = submenu.getBoundingClientRect();
      const margin = 8 * scale;

      // Flips left when there is not enough scaled room to the right of the parent menu.
      expect(subRect.left).toBeLessThan(parentRect.left);
      expect(subRect.left).toBeGreaterThanOrEqual(margin - 0.01);
      expect(subRect.right).toBeLessThanOrEqual(899 - margin + 0.01);
      expect(subRect.top).toBeGreaterThanOrEqual(margin - 0.01);
      expect(subRect.bottom).toBeLessThanOrEqual(844 - margin + 0.01);
    },
  );

  it("preserves keyboard navigation, submenu Escape/selection, and focus return under 125% zoom", () => {
    setViewport(899, 844, "1.25");
    mockZoomedMenuGeometry({ default: { width: 180, height: 140 } });

    const trigger = document.createElement("button");
    trigger.textContent = "More";
    document.body.append(trigger);
    trigger.focus();

    const onSelect = vi.fn();
    const onClose = vi.fn();
    const items: MenuItem[] = [
      { label: "First", onSelect: vi.fn() },
      {
        label: "More actions",
        children: [{ label: "Archive", onSelect }],
      },
    ];

    render(<Menu x={760} y={780} trigger={trigger} label="Thread menu" items={items} onClose={onClose} />);
    const first = screen.getByRole("menuitem", { name: "First" });
    expect(first).toHaveFocus();

    fireEvent.keyDown(first, { key: "ArrowDown" });
    const more = screen.getByRole("menuitem", { name: "More actions" });
    expect(more).toHaveFocus();

    fireEvent.keyDown(more, { key: "ArrowRight" });
    const archive = screen.getByRole("menuitem", { name: "Archive" });
    expect(archive).toHaveFocus();

    // Escape in submenu returns to parent item without closing the root menu.
    fireEvent.keyDown(archive, { key: "Escape" });
    expect(screen.queryByRole("menu", { name: "More actions" })).toBeNull();
    expect(more).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();

    // Reopen submenu and select an item -> closes menu and returns focus to trigger.
    fireEvent.click(more);
    fireEvent.click(screen.getByRole("menuitem", { name: "Archive" }));
    expect(onSelect).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
    expect(trigger).toHaveFocus();

    trigger.remove();
  });

  it("re-clamps inside the viewport when keepOpen items grow without stealing focus from the focused child", () => {
    setViewport(800, 400, "");
    let height = 140;
    Object.defineProperty(HTMLElement.prototype, "offsetWidth", { configurable: true, get: () => 200 });
    Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => height });
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("popup-menu")) {
        const left = Number.parseFloat(this.style.left || "0");
        const top = Number.parseFloat(this.style.top || "0");
        return new DOMRect(left, top, 200, height);
      }
      return new DOMRect(0, 0, 0, 0);
    });

    const compact: MenuItem[] = [
      { label: "By project", keepOpen: true, radio: true, selected: false, onSelect: vi.fn() },
      { label: "Conversation list", keepOpen: true, radio: true, selected: true, onSelect: vi.fn() },
    ];
    const expanded: MenuItem[] = [
      { label: "By project", keepOpen: true, radio: true, selected: true, onSelect: vi.fn() },
      { label: "Conversation list", keepOpen: true, radio: true, selected: false, onSelect: vi.fn() },
      { label: "Project grouping", onSelect: vi.fn() },
      { label: "Project order", onSelect: vi.fn() },
    ];

    const { rerender } = render(<Menu x={120} y={240} label="Sidebar display options" items={compact} onClose={vi.fn()} />);
    const menu = screen.getByRole("menu", { name: "Sidebar display options" });
    const convRadio = screen.getByRole("menuitemradio", { name: "Conversation list" });
    convRadio.focus();
    expect(convRadio).toHaveFocus();
    expect(menu.getBoundingClientRect().bottom).toBe(380);

    // Growing the menu taller while a child radio holds focus re-clamps top without stealing focus.
    height = 240;
    rerender(<Menu x={120} y={240} label="Sidebar display options" items={expanded} onClose={vi.fn()} />);
    expect(menu.getBoundingClientRect().bottom).toBeLessThanOrEqual(392);
    expect(convRadio).toHaveFocus();
  });
});
