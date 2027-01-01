import { readFileSync } from "node:fs";
import path from "node:path";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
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
  vi.useRealTimers();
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

describe("UX-583: submenu dismissal under stationary pointer", () => {
  const sidebarItems = (): MenuItem[] => [
    {
      label: "Project order",
      value: "Created",
      children: [
        { label: "Last user message", onSelect: vi.fn() },
        { label: "Created", onSelect: vi.fn() },
      ],
    },
    {
      label: "Chat order",
      value: "Last user message",
      children: [
        { label: "Updated", onSelect: vi.fn() },
        { label: "Created", onSelect: vi.fn() },
      ],
    },
  ];

  it("ignores synthesized pointerenter/mouseenter after Escape until pointer moves, and closes on second Escape", () => {
    vi.useFakeTimers();
    setViewport(390, 844, "1.25");
    mockZoomedMenuGeometry({ default: { width: 220, height: 180 } });

    const trigger = document.createElement("button");
    trigger.textContent = "Sidebar display";
    document.body.append(trigger);
    trigger.focus();

    const onClose = vi.fn();
    render(<Menu x={24} y={80} trigger={trigger} label="Sidebar display options" items={sidebarItems()} onClose={onClose} />);

    const chatOrder = screen.getByRole("menuitem", { name: "Chat order" });
    fireEvent.pointerEnter(chatOrder, { clientX: 120, clientY: 180 });
    act(() => { vi.advanceTimersByTime(100); });
    const submenu = screen.getByRole("menu", { name: "Chat order" });
    const submenuItem = screen.getByRole("menuitem", { name: "Updated" });
    expect(submenu).toBeInTheDocument();

    // Escape closes submenu and returns focus to Chat order without closing the root menu.
    fireEvent.keyDown(submenuItem, { key: "Escape" });
    expect(screen.queryByRole("menu", { name: "Chat order" })).toBeNull();
    expect(chatOrder).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();

    // Browser synthesizes hover events at the exact stationary pointer coordinates: must not reopen.
    fireEvent.mouseEnter(chatOrder, { clientX: 120, clientY: 180 });
    fireEvent.pointerEnter(chatOrder, { clientX: 120, clientY: 180 });
    fireEvent.pointerMove(chatOrder, { clientX: 120, clientY: 180 });
    act(() => { vi.advanceTimersByTime(150); });
    expect(screen.queryByRole("menu", { name: "Chat order" })).toBeNull();

    // Second Escape closes the parent menu cleanly and restores trigger focus.
    fireEvent.keyDown(chatOrder, { key: "Escape" });
    expect(onClose).toHaveBeenCalledOnce();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });

  it("ignores stationary hover after ArrowLeft, reopens on deliberate pointermove or keyboard ArrowRight/Enter", () => {
    vi.useFakeTimers();
    setViewport(320, 844, "1.25");
    mockZoomedMenuGeometry({ default: { width: 220, height: 180 } });

    render(<Menu x={16} y={60} label="Sidebar display options" items={sidebarItems()} onClose={vi.fn()} />);
    const projectOrder = screen.getByRole("menuitem", { name: "Project order" });
    const chatOrder = screen.getByRole("menuitem", { name: "Chat order" });

    fireEvent.pointerEnter(chatOrder, { clientX: 120, clientY: 180 });
    act(() => { vi.advanceTimersByTime(100); });
    expect(screen.getByRole("menu", { name: "Chat order" })).toBeInTheDocument();

    // ArrowLeft dismisses submenu; stationary re-entry at same coords must stay closed.
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "Updated" }), { key: "ArrowLeft" });
    expect(screen.queryByRole("menu", { name: "Chat order" })).toBeNull();
    expect(chatOrder).toHaveFocus();

    fireEvent.pointerEnter(chatOrder, { clientX: 120, clientY: 180 });
    act(() => { vi.advanceTimersByTime(150); });
    expect(screen.queryByRole("menu", { name: "Chat order" })).toBeNull();

    // Deliberate movement on the same submenu item reopens it.
    fireEvent.pointerMove(chatOrder, { clientX: 128, clientY: 184 });
    act(() => { vi.advanceTimersByTime(100); });
    expect(screen.getByRole("menu", { name: "Chat order" })).toBeInTheDocument();

    // Moving inside the submenu before Escape updates the stationary coordinate baseline.
    fireEvent.pointerMove(screen.getByRole("menuitem", { name: "Updated" }), { clientX: 128, clientY: 140 });
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "Updated" }), { key: "Escape" });
    fireEvent.pointerEnter(projectOrder, { clientX: 128, clientY: 140 });
    act(() => { vi.advanceTimersByTime(150); });
    expect(screen.queryByRole("menu", { name: "Project order" })).toBeNull();

    // Deliberate move onto another submenu item opens that submenu.
    fireEvent.pointerMove(projectOrder, { clientX: 132, clientY: 144 });
    fireEvent.pointerEnter(projectOrder, { clientX: 132, clientY: 144 });
    act(() => { vi.advanceTimersByTime(100); });
    expect(screen.getByRole("menu", { name: "Project order" })).toBeInTheDocument();

    // Keyboard ArrowRight and click/Enter activation still open after Escape while pointer stays still.
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "Last user message" }), { key: "Escape" });
    expect(projectOrder).toHaveFocus();
    fireEvent.keyDown(projectOrder, { key: "ArrowRight" });
    expect(screen.getByRole("menu", { name: "Project order" })).toBeInTheDocument();

    fireEvent.keyDown(screen.getByRole("menuitem", { name: "Last user message" }), { key: "Escape" });
    fireEvent.click(projectOrder);
    expect(screen.getByRole("menu", { name: "Project order" })).toBeInTheDocument();
  });

  it("keeps keepOpen radio submenu dismissed on stationary pointer after selection + Escape, and closes root on second Escape", () => {
    vi.useFakeTimers();
    setViewport(320, 844, "1.25");
    mockZoomedMenuGeometry({ default: { width: 220, height: 180 } });

    const trigger = document.createElement("button");
    trigger.textContent = "Sidebar display";
    document.body.append(trigger);
    trigger.focus();

    const onSelectRadio = vi.fn();
    const onClose = vi.fn();
    const items: MenuItem[] = [
      {
        label: "Chat order",
        children: [
          { label: "Updated", keepOpen: true, radio: true, selected: true, onSelect: vi.fn() },
          { label: "Last user message", keepOpen: true, radio: true, selected: false, onSelect: onSelectRadio },
        ],
      },
    ];

    render(<Menu x={16} y={60} trigger={trigger} label="Sidebar display options" items={items} onClose={onClose} />);
    const chatOrder = screen.getByRole("menuitem", { name: "Chat order" });
    fireEvent.pointerEnter(chatOrder, { clientX: 120, clientY: 180 });
    act(() => { vi.advanceTimersByTime(100); });

    const radio = screen.getByRole("menuitemradio", { name: "Last user message" });
    fireEvent.pointerDown(radio, { clientX: 124, clientY: 192 });
    fireEvent.click(radio);
    expect(onSelectRadio).toHaveBeenCalledOnce();
    expect(screen.getByRole("menu", { name: "Chat order" })).toBeInTheDocument();

    fireEvent.keyDown(radio, { key: "Escape" });
    expect(screen.queryByRole("menu", { name: "Chat order" })).toBeNull();
    expect(chatOrder).toHaveFocus();

    fireEvent.pointerEnter(chatOrder, { clientX: 124, clientY: 192 });
    act(() => { vi.advanceTimersByTime(150); });
    expect(screen.queryByRole("menu", { name: "Chat order" })).toBeNull();

    fireEvent.keyDown(chatOrder, { key: "Escape" });
    expect(onClose).toHaveBeenCalledOnce();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });

  it("guards ancestor L0 menu when L2 submenu closes with Escape under a stationary pointer", () => {
    vi.useFakeTimers();
    setViewport(320, 844, "1.25");
    mockZoomedMenuGeometry({ default: { width: 220, height: 180 } });

    const items: MenuItem[] = [
      {
        label: "Folder",
        children: [
          {
            label: "Grouping",
            children: [{ label: "Alpha", onSelect: vi.fn() }],
          },
        ],
      },
      {
        label: "Other branch",
        children: [{ label: "Beta", onSelect: vi.fn() }],
      },
    ];

    render(<Menu x={16} y={60} label="Folder menu" items={items} onClose={vi.fn()} />);
    const folder = screen.getByRole("menuitem", { name: "Folder" });
    const otherBranch = screen.getByRole("menuitem", { name: "Other branch" });

    fireEvent.pointerEnter(folder, { clientX: 120, clientY: 160 });
    act(() => { vi.advanceTimersByTime(100); });
    const grouping = screen.getByRole("menuitem", { name: "Grouping" });

    fireEvent.pointerMove(grouping, { clientX: 120, clientY: 180 });
    fireEvent.pointerEnter(grouping, { clientX: 120, clientY: 180 });
    act(() => { vi.advanceTimersByTime(100); });
    const alpha = screen.getByRole("menuitem", { name: "Alpha" });

    // Dismiss L2 via Escape while pointer remains stationary at (120, 180) over L0's "Other branch".
    fireEvent.keyDown(alpha, { key: "Escape" });
    expect(screen.queryByRole("menu", { name: "Grouping" })).toBeNull();
    expect(screen.getByRole("menu", { name: "Folder" })).toBeInTheDocument();
    expect(grouping).toHaveFocus();

    fireEvent.pointerEnter(otherBranch, { clientX: 120, clientY: 180 });
    act(() => { vi.advanceTimersByTime(150); });
    expect(screen.queryByRole("menu", { name: "Other branch" })).toBeNull();
    expect(screen.getByRole("menu", { name: "Folder" })).toBeInTheDocument();
  });
});

describe("UX-601: zoomed phone max-width clamping and wrapping", () => {
  it.each([
    [320, "1.125", 268, 230, 230],
    [320, "1.25", 240, 230, 230],
    [320, "1.25", 240, 408, 240],
    [390, "1.25", 296, 230, 230],
  ] as const)(
    "clamps root and submenu maxWidth/minWidth and left inside %ipx @ zoom %s (minWidth=%i)",
    (vpWidth, zoom, expectedMaxWidth, requestedMinWidth, expectedMinWidth) => {
      setViewport(vpWidth, 844, zoom);
      const scale = Number.parseFloat(zoom);
      mockZoomedMenuGeometry({ default: { width: expectedMaxWidth, height: 180 } });

      const longPurpose = "feature-64-char-worktree-purpose-without-spaces-for-phone-layout";
      const longProject = "vendor-sdk-with-a-rather-long-repository-name-without-spaces-for-phone-wrapping";
      const items: MenuItem[] = [
        { label: longPurpose, selected: true, leadCheck: true, onSelect: vi.fn() },
        { label: "Revert hunk (partly staged: unstage it first)", disabled: true, onSelect: vi.fn() },
        {
          label: longProject,
          children: [{ label: "Submenu project action with very long unbroken label_1234567890", onSelect: vi.fn() }],
        },
      ];

      render(<Menu x={vpWidth - 20} y={40} label="Checkout" minWidth={requestedMinWidth} items={items} onClose={vi.fn()} />);

      const menu = screen.getByRole("menu", { name: "Checkout" });
      expect(menu.style.maxWidth).toBe(`${expectedMaxWidth}px`);
      expect(menu.style.minWidth).toBe(`${expectedMinWidth}px`);
      const rect = menu.getBoundingClientRect();
      expect(rect.left).toBeGreaterThanOrEqual(8 * scale - 0.01);
      expect(rect.right).toBeLessThanOrEqual(vpWidth - 8 * scale + 0.01);

      const disabledItem = screen.getByRole("menuitem", { name: "Revert hunk (partly staged: unstage it first)" });
      expect(disabledItem).toBeDisabled();
      expect(disabledItem.querySelector(".menu-label")).toHaveTextContent("Revert hunk (partly staged: unstage it first)");

      const triggerItem = screen.getByRole("menuitem", { name: longProject });
      fireEvent.click(triggerItem);
      const submenu = screen.getByRole("menu", { name: longProject });
      expect(submenu.style.maxWidth).toBe(`${expectedMaxWidth}px`);
      const subRect = submenu.getBoundingClientRect();
      expect(subRect.left).toBeGreaterThanOrEqual(8 * scale - 0.01);
      expect(subRect.right).toBeLessThanOrEqual(vpWidth - 8 * scale + 0.01);
    },
  );

  it("omits inline maxWidth on wide desktop viewports so Turn/Commit CSS max-width rules stay active", () => {
    setViewport(1400, 900, "");
    mockZoomedMenuGeometry({ default: { width: 380, height: 180 } });

    render(
      <Menu
        x={100}
        y={40}
        label="Commit"
        minWidth={380}
        items={[{ label: "Latest commit", onSelect: vi.fn() }]}
        onClose={vi.fn()}
      />,
    );

    const menu = screen.getByRole("menu", { name: "Commit" });
    expect(menu.style.minWidth).toBe("380px");
    expect(menu.style.maxWidth).toBe("");
  });

  it("defines flex wrapping and shrink rules in popovers-toasts.css so long labels and headings stay inside menu bounds", () => {
    const css = readFileSync(path.resolve(__dirname, "../../product/ui/styles/popovers-toasts.css"), "utf8");
    expect(css).toMatch(/\.popup-menu\s+\.menu-heading\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*anywhere;/s);
    expect(css).toMatch(/\.popup-menu\s+button\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
    expect(css).toMatch(/\.popup-menu\s+\.menu-label\s*\{[^}]*flex:\s*1 1 auto;[^}]*min-width:\s*0;[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*anywhere;/s);
    expect(css).toMatch(/\.popup-menu\s+button\s*>\s*svg\s*\{[^}]*flex-shrink:\s*0;/s);
    expect(css).toMatch(/\.popup-menu\s+\.menu-chev\s*\{[^}]*flex-shrink:\s*0;/s);
    expect(css).toMatch(/\.popup-menu\s+\.menu-check\s*\{[^}]*flex-shrink:\s*0;/s);
  });
});
