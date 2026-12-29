import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { viewportBounds } from "../../usePopover";
import { NativeSelect, type NativeSelectOption } from "../index";

describe("NativeSelect scaled viewport bounds (UX-608)", () => {
  const originalInnerWidth = window.innerWidth;
  const originalInnerHeight = window.innerHeight;
  const originalOffsetWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
  const originalOffsetHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
  const originalScrollHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollHeight");

  const OPTIONS: NativeSelectOption[] = [
    { value: "fast", label: "Fast" },
    { value: "balanced", label: "Balanced" },
    { value: "thorough", label: "Thorough", disabled: true },
    { value: "max", label: "Max" },
  ];

  const SHORTCUT_OPTIONS: NativeSelectOption[] = [
    { value: "enter", label: "Enter" },
    { value: "mod-enter-multiline", label: "⌘ Enter when the message has several lines" },
    { value: "mod-enter", label: "⌘ Enter" },
  ];

  function setViewport(width: number, height: number, zoom = "") {
    Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
    Object.defineProperty(window, "innerHeight", { configurable: true, value: height });
    if (zoom) document.documentElement.style.setProperty("zoom", zoom);
    else document.documentElement.style.removeProperty("zoom");
  }

  function mockSelectGeometry({
    triggerRect,
    naturalWidth,
    naturalHeight,
  }: {
    triggerRect: DOMRect;
    naturalWidth: number;
    naturalHeight: number;
  }) {
    const parsePx = (value: string) => (value ? Number.parseFloat(value) : Number.NaN);
    const popoverWidth = (el: HTMLElement) => {
      const minW = parsePx(el.style.minWidth);
      const maxW = parsePx(el.style.maxWidth);
      let width = naturalWidth;
      if (Number.isFinite(maxW)) width = Math.min(width, maxW);
      if (Number.isFinite(minW)) width = Math.max(width, minW);
      return Math.max(0, width);
    };
    const popoverHeight = (el: HTMLElement) => {
      const maxH = parsePx(el.style.maxHeight);
      const cap = Number.isFinite(maxH) ? maxH : 280;
      return Math.max(0, Math.min(naturalHeight, cap));
    };

    Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
      configurable: true,
      get() {
        return (this as HTMLElement).classList.contains("native-select-popover")
          ? popoverWidth(this as HTMLElement)
          : 0;
      },
    });
    Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
      configurable: true,
      get() {
        return (this as HTMLElement).classList.contains("native-select-popover")
          ? popoverHeight(this as HTMLElement)
          : 0;
      },
    });
    Object.defineProperty(HTMLElement.prototype, "scrollHeight", {
      configurable: true,
      get() {
        return (this as HTMLElement).classList.contains("native-select-popover")
          ? naturalHeight
          : 0;
      },
    });
    return vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const { scale } = viewportBounds();
      if (this.classList.contains("native-select-popover")) {
        const left = Number.parseFloat(this.style.left || "0") * scale;
        const top = Number.parseFloat(this.style.top || "0") * scale;
        return new DOMRect(left, top, popoverWidth(this) * scale, popoverHeight(this) * scale);
      }
      if (this.getAttribute("aria-haspopup") === "listbox") {
        return triggerRect;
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
    if (originalScrollHeight) Object.defineProperty(HTMLElement.prototype, "scrollHeight", originalScrollHeight);
    else delete (HTMLElement.prototype as { scrollHeight?: number }).scrollHeight;
  });

  it.each([0.875, 1, 1.125, 1.25])(
    "clamps right-edge and narrow-viewport listboxes inside 8px margins at %sx zoom",
    (scale) => {
      // Wide desktop right-edge control (Chat shortcuts at 1400x760)
      setViewport(1400, 760, scale === 1 ? "" : String(scale));
      mockSelectGeometry({
        triggerRect: new DOMRect(1141, 220, 220, 40),
        naturalWidth: 280,
        naturalHeight: 112,
      });

      const wideView = render(
        <NativeSelect options={SHORTCUT_OPTIONS} value="enter" onChange={vi.fn()} ariaLabel="Send shortcut" />,
      );
      fireEvent.click(screen.getByRole("button", { name: "Send shortcut" }));
      const wideRect = screen.getByRole("listbox", { name: "Send shortcut" }).getBoundingClientRect();
      const margin = 8 * scale;
      expect(wideRect.left).toBeGreaterThanOrEqual(margin - 0.01);
      expect(wideRect.right).toBeLessThanOrEqual(1400 - margin + 0.01);
      expect(wideRect.top).toBeGreaterThanOrEqual(margin - 0.01);
      expect(wideRect.bottom).toBeLessThanOrEqual(760 - margin + 0.01);
      wideView.unmount();

      // Narrow phone viewport with a wide trigger and long option labels (320x844)
      setViewport(320, 844, scale === 1 ? "" : String(scale));
      mockSelectGeometry({
        triggerRect: new DOMRect(16, 180, 288, 44),
        naturalWidth: 340,
        naturalHeight: 132,
      });

      render(
        <NativeSelect options={SHORTCUT_OPTIONS} value="enter" onChange={vi.fn()} ariaLabel="Narrow shortcut" />,
      );
      fireEvent.click(screen.getByRole("button", { name: "Narrow shortcut" }));
      const narrowListbox = screen.getByRole("listbox", { name: "Narrow shortcut" });
      const narrowRect = narrowListbox.getBoundingClientRect();
      const expectedMaxWidth = Math.floor(320 / scale - 16);
      expect(Number.parseFloat(narrowListbox.style.maxWidth)).toBe(expectedMaxWidth);
      expect(Number.parseFloat(narrowListbox.style.minWidth)).toBeLessThanOrEqual(expectedMaxWidth);
      expect(narrowRect.left).toBeGreaterThanOrEqual(margin - 0.01);
      expect(narrowRect.right).toBeLessThanOrEqual(320 - margin + 0.01);
      expect(narrowRect.top).toBeGreaterThanOrEqual(margin - 0.01);
      expect(narrowRect.bottom).toBeLessThanOrEqual(844 - margin + 0.01);
    },
  );

  it("flips above a bottom-edge trigger at 390x844 and 125% zoom so options stay clickable", () => {
    setViewport(390, 844, "1.25");
    const triggerRect = new DOMRect(20, 770, 350, 44);
    mockSelectGeometry({
      triggerRect,
      naturalWidth: 260,
      naturalHeight: 120,
    });

    const onChange = vi.fn();
    render(
      <NativeSelect
        options={[
          { value: "", label: "Checks only" },
          { value: "verify", label: "Verify CSV" },
        ]}
        value=""
        onChange={onChange}
        ariaLabel="Plan step"
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Plan step" }));
    const listbox = screen.getByRole("listbox", { name: "Plan step" });
    const rect = listbox.getBoundingClientRect();

    expect(rect.top).toBeGreaterThanOrEqual(8 * 1.25 - 0.01);
    expect(rect.bottom).toBeLessThanOrEqual(triggerRect.top - 6 * 1.25 + 0.01);

    fireEvent.click(screen.getByRole("option", { name: "Verify CSV" }));
    expect(onChange).toHaveBeenCalledWith("verify");
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  });

  it("bounds long scrolling lists inside short zoomed viewports, wraps Home->ArrowUp focus, and restores focus on Escape", () => {
    setViewport(320, 420, "1.25");
    const triggerRect = new DOMRect(16, 280, 288, 44);
    mockSelectGeometry({
      triggerRect,
      naturalWidth: 240,
      naturalHeight: 460,
    });

    const roleOptions: NativeSelectOption[] = [
      { value: "builder", label: "Builder" },
      { value: "reviewer", label: "Reviewer" },
      { value: "architect", label: "Architect" },
      { value: "planner", label: "Planner" },
      { value: "auditor", label: "Auditor" },
      { value: "designer", label: "Designer" },
      { value: "researcher", label: "Researcher" },
      { value: "custom", label: "Custom" },
    ];

    function RoleHarness() {
      const [role, setRole] = useState("reviewer");
      return <NativeSelect options={roleOptions} value={role} onChange={setRole} ariaLabel="New role type" />;
    }

    render(<RoleHarness />);
    const trigger = screen.getByRole("button", { name: "New role type" });
    fireEvent.click(trigger);

    const listbox = screen.getByRole("listbox", { name: "New role type" });
    const rect = listbox.getBoundingClientRect();
    const scale = 1.25;
    // Local height is 336px; trigger top is 224px -> spaceAbove = 210px, spaceBelow = 62.8px -> flips above with maxHeight <= 210px.
    expect(rect.top).toBeGreaterThanOrEqual(8 * scale - 0.01);
    expect(rect.bottom).toBeLessThanOrEqual(triggerRect.top - 6 * scale + 0.01);
    expect(Number.parseFloat(listbox.style.maxHeight)).toBeLessThanOrEqual(210);
    expect(listbox.scrollHeight).toBeGreaterThan(listbox.offsetHeight);

    // Home -> Builder, ArrowUp -> wraps to Custom, Space selects Custom and focuses trigger
    fireEvent.keyDown(listbox, { key: "Home" });
    expect(document.activeElement).toBe(screen.getByRole("option", { name: "Builder" }));
    fireEvent.keyDown(listbox, { key: "ArrowUp" });
    expect(document.activeElement).toBe(screen.getByRole("option", { name: "Custom" }));
    fireEvent.keyDown(listbox, { key: " " });
    expect(trigger).toHaveTextContent("Custom");
    expect(document.activeElement).toBe(trigger);

    // Reopen via keyboard ArrowDown and press Escape -> closes and returns focus to trigger
    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    const reopened = screen.getByRole("listbox", { name: "New role type" });
    fireEvent.keyDown(reopened, { key: "Escape" });
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(document.activeElement).toBe(trigger);
  });

  it("clamps dialog-portalled listboxes inside scaled viewport bounds", () => {
    setViewport(390, 844, "1.25");
    mockSelectGeometry({
      triggerRect: new DOMRect(160, 740, 210, 40),
      naturalWidth: 260,
      naturalHeight: 160,
    });

    function DialogSelect() {
      const [val, setVal] = useState("fast");
      return (
        <dialog open data-testid="zoomed-dialog">
          <NativeSelect options={OPTIONS} value={val} onChange={setVal} ariaLabel="Dialog scaled" />
        </dialog>
      );
    }

    render(<DialogSelect />);
    const dialog = screen.getByTestId("zoomed-dialog");
    const trigger = screen.getByRole("button", { name: "Dialog scaled" });
    fireEvent.click(trigger);

    const listbox = screen.getByRole("listbox", { name: "Dialog scaled" });
    expect(dialog.contains(listbox)).toBe(true);
    const rect = listbox.getBoundingClientRect();
    expect(rect.left).toBeGreaterThanOrEqual(8 * 1.25 - 0.01);
    expect(rect.right).toBeLessThanOrEqual(390 - 8 * 1.25 + 0.01);
    expect(rect.top).toBeGreaterThanOrEqual(8 * 1.25 - 0.01);
    expect(rect.bottom).toBeLessThanOrEqual(844 - 8 * 1.25 + 0.01);

    fireEvent.keyDown(listbox, { key: "Escape" });
    expect(document.activeElement).toBe(trigger);
  });

  it("keeps a top-edge trigger below and clamps maxHeight to spaceBelow in a short zoomed viewport", () => {
    setViewport(390, 360, "1.25");
    const triggerRect = new DOMRect(20, 20, 240, 40);
    mockSelectGeometry({
      triggerRect,
      naturalWidth: 240,
      naturalHeight: 420,
    });

    render(
      <NativeSelect
        options={[
          { value: "1", label: "One" },
          { value: "2", label: "Two" },
          { value: "3", label: "Three" },
          { value: "4", label: "Four" },
          { value: "5", label: "Five" },
        ]}
        value="1"
        onChange={vi.fn()}
        ariaLabel="Top-edge select"
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Top-edge select" }));
    const listbox = screen.getByRole("listbox", { name: "Top-edge select" });
    const rect = listbox.getBoundingClientRect();
    const scale = 1.25;
    // Local height = 288; triggerBottom = 48 -> spaceBelow = 288 - (48 + 6) - 8 = 226.
    expect(rect.top).toBeGreaterThanOrEqual(triggerRect.bottom + 6 * scale - 0.01);
    expect(rect.bottom).toBeLessThanOrEqual(360 - 8 * scale + 0.01);
    expect(Number.parseFloat(listbox.style.maxHeight)).toBe(226);
  });

  it("preserves scrollTop and avoids re-measuring on parent re-render with equivalent inline options", () => {
    setViewport(390, 420, "1.25");
    const triggerRect = new DOMRect(20, 20, 240, 40);
    const rectSpy = mockSelectGeometry({
      triggerRect,
      naturalWidth: 240,
      naturalHeight: 460,
    });

    function InlineOptionsParent() {
      const [count, setCount] = useState(0);
      const [val, setVal] = useState("a");
      return (
        <div>
          <button type="button" onClick={() => setCount((c) => c + 1)}>
            Rerender {count}
          </button>
          <NativeSelect
            options={[
              { value: "a", label: "Alpha" },
              { value: "b", label: "Beta" },
              { value: "c", label: "Gamma" },
              { value: "d", label: "Delta" },
            ]}
            value={val}
            onChange={setVal}
            ariaLabel="Inline select"
          />
        </div>
      );
    }

    render(<InlineOptionsParent />);
    fireEvent.click(screen.getByRole("button", { name: "Inline select" }));
    const listbox = screen.getByRole("listbox", { name: "Inline select" });
    listbox.scrollTop = 48;
    const callsBefore = rectSpy.mock.calls.length;

    fireEvent.click(screen.getByRole("button", { name: "Rerender 0" }));
    expect(screen.getByRole("button", { name: "Rerender 1" })).toBeInTheDocument();
    expect(listbox.scrollTop).toBe(48);
    expect(rectSpy.mock.calls.length).toBe(callsBefore);
  });
});
