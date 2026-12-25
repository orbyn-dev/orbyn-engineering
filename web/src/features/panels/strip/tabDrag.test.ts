import { createElement, useRef } from "react";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { RightTab } from "../../../product/state/ui";
import { dropGap, landing, moveIndex, slotShift, useTabDrag } from "./tabDrag";

function VariableTabStrip({ shown, onMove }: { shown: readonly RightTab[]; onMove(id: RightTab, to: number): void }) {
  const list = useRef<HTMLDivElement>(null);
  const { drag, start } = useTabDrag({ list, shown, onMove });
  return createElement(
    "div",
    null,
    createElement(
      "div",
      { ref: list, className: "ctx-tabs" },
      ...shown.map((id) =>
        createElement(
          "div",
          { key: id, className: "ctx-tab", "data-tab": id, onPointerDown: start(id) },
          createElement("button", { type: "button", role: "tab", className: "ctx-tab-btn" }, id),
          createElement("button", { type: "button", className: "ctx-tab-close", "aria-label": `Close ${id}` }, "×"),
        ),
      ),
    ),
    drag
      ? createElement(
          "output",
          { "data-testid": "drag-state" },
          `${drag.id}:${drag.from}->${drag.to}:w=${drag.width}:ins=${drag.insertLeft}`,
        )
      : null,
  );
}

describe("where a dragged tab lands", () => {
  it("counts the slot centres the pointer has passed, and lands one earlier when it moved right of itself", () => {
    const centers = [40, 120, 200, 280];
    expect(dropGap(centers, 5)).toBe(0);
    expect(dropGap(centers, 150)).toBe(2);
    expect(dropGap(centers, 400)).toBe(4);
    expect(landing(1, 0)).toBe(0);
    expect(landing(1, 1)).toBe(1);
    expect(landing(1, 2)).toBe(1);
    expect(landing(1, 4)).toBe(3);
  });

  it("slides only the slots between the old place and the new one, one pitch toward the gap", () => {
    expect([0, 1, 2, 3].map((at) => slotShift(at, 0, 2))).toEqual([0, -92, -92, 0]);
    expect([0, 1, 2, 3].map((at) => slotShift(at, 3, 1))).toEqual([0, 92, 92, 0]);
    expect([0, 1, 2, 3].map((at) => slotShift(at, 2, 2))).toEqual([0, 0, 0, 0]);
  });

  it("supports an explicit variable-width pitch in slotShift", () => {
    expect([0, 1, 2, 3].map((at) => slotShift(at, 0, 2, 124))).toEqual([0, -124, -124, 0]);
    expect([0, 1, 2, 3].map((at) => slotShift(at, 3, 1, 124))).toEqual([0, 124, 124, 0]);
  });

  it("measures variable-width tabs in .ctx-tabs coordinates and ignores presses on .ctx-tab-close", () => {
    const widths = [100, 140, 90];
    const lefts = [0, 102, 244];
    const listLeft = 40;
    const spy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("ctx-tabs")) {
        return { left: listLeft, right: listLeft + 334, width: 334, top: 0, bottom: 30, height: 30, x: listLeft, y: 0, toJSON: () => ({}) } as DOMRect;
      }
      const at = this.dataset.tab ? [...(this.parentElement?.querySelectorAll(".ctx-tab") ?? [])].indexOf(this) : 0;
      const left = listLeft + (lefts[at] ?? 0);
      const width = widths[at] ?? 80;
      return { left, right: left + width, width, top: 0, bottom: 30, height: 30, x: left, y: 0, toJSON: () => ({}) } as DOMRect;
    });
    const onMove = vi.fn();
    try {
      render(createElement(VariableTabStrip, { shown: ["diff", "activity", "terminal"], onMove }));
      // Pressing the close button must never start a drag.
      fireEvent.pointerDown(screen.getByRole("button", { name: "Close activity" }), { button: 0, pointerId: 1, clientX: listLeft + 230, clientY: 15 });
      fireEvent.pointerMove(window, { pointerId: 1, clientX: listLeft + 10, clientY: 15 });
      expect(screen.queryByTestId("drag-state")).toBeNull();
      fireEvent.pointerUp(window, { pointerId: 1, clientX: listLeft + 10, clientY: 15 });

      // Dragging the 140px "activity" tab to the first slot reports its width and drop slot left edge (0).
      fireEvent.pointerDown(screen.getByRole("tab", { name: "activity" }), { button: 0, pointerId: 2, clientX: listLeft + 170, clientY: 15 });
      fireEvent.pointerMove(window, { pointerId: 2, clientX: listLeft + 10, clientY: 15 });
      expect(screen.getByTestId("drag-state")).toHaveTextContent("activity:1->0:w=140:ins=0");

      // Dragging past the end sets insertLeft to the last tab's right edge (244 + 90 = 334).
      fireEvent.pointerMove(window, { pointerId: 2, clientX: listLeft + 350, clientY: 15 });
      expect(screen.getByTestId("drag-state")).toHaveTextContent("activity:1->2:w=140:ins=334");
      fireEvent.pointerUp(window, { pointerId: 2, clientX: listLeft + 350, clientY: 15 });
      expect(onMove).toHaveBeenCalledWith("activity", 2);

      // Dragging tab 0 ("diff") right past tab 1's center (172) into gap=2 (to=1) puts insertLeft at metrics[2].left (244).
      fireEvent.pointerDown(screen.getByRole("tab", { name: "diff" }), { button: 0, pointerId: 4, clientX: listLeft + 50, clientY: 15 });
      fireEvent.pointerMove(window, { pointerId: 4, clientX: listLeft + 210, clientY: 15 });
      expect(screen.getByTestId("drag-state")).toHaveTextContent("diff:0->1:w=100:ins=244");
      fireEvent.pointerUp(window, { pointerId: 4, clientX: listLeft + 210, clientY: 15 });
    } finally {
      spy.mockRestore();
    }
  });

  it("accounts for horizontal scrollLeft when computing drag insertion offset", () => {
    const widths = [100, 140, 90];
    const lefts = [0, 102, 244];
    const listLeft = 40;
    const scrollOffset = 80;
    const scrollSpy = vi.spyOn(HTMLElement.prototype, "scrollLeft", "get").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("ctx-tabs") ? scrollOffset : 0;
    });
    const rectSpy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("ctx-tabs")) {
        return { left: listLeft, right: listLeft + 200, width: 200, top: 0, bottom: 30, height: 30, x: listLeft, y: 0, toJSON: () => ({}) } as DOMRect;
      }
      const at = this.dataset.tab ? [...(this.parentElement?.querySelectorAll(".ctx-tab") ?? [])].indexOf(this) : 0;
      const left = listLeft + (lefts[at] ?? 0) - scrollOffset;
      const width = widths[at] ?? 80;
      return { left, right: left + width, width, top: 0, bottom: 30, height: 30, x: left, y: 0, toJSON: () => ({}) } as DOMRect;
    });
    const onMove = vi.fn();
    try {
      render(createElement(VariableTabStrip, { shown: ["diff", "activity", "terminal"], onMove }));
      fireEvent.pointerDown(screen.getByRole("tab", { name: "activity" }), { button: 0, pointerId: 3, clientX: listLeft + 90, clientY: 15 });
      fireEvent.pointerMove(window, { pointerId: 3, clientX: listLeft - 60, clientY: 15 });
      expect(screen.getByTestId("drag-state")).toHaveTextContent("activity:1->0:w=140:ins=0");
      fireEvent.pointerMove(window, { pointerId: 3, clientX: listLeft + 220, clientY: 15 });
      expect(screen.getByTestId("drag-state")).toHaveTextContent("activity:1->2:w=140:ins=334");
      fireEvent.pointerUp(window, { pointerId: 3, clientX: listLeft + 220, clientY: 15 });
      expect(onMove).toHaveBeenCalledWith("activity", 2);
    } finally {
      scrollSpy.mockRestore();
      rectSpy.mockRestore();
    }
  });

  it("gives the store the index in the whole row, past tabs that are closed or folded away", () => {
    const order: RightTab[] = ["diff", "browser", "activity", "review", "tools", "file:%5B%22t%22%2C%22a.ts%22%5D"];
    // Tools is closed and the file is folded: only diff, browser, activity and review are shown.
    const shown: RightTab[] = ["diff", "browser", "activity", "review"];
    expect(moveIndex(order, shown, "review", 0)).toBe(0);
    expect(moveIndex(order, shown, "diff", 3)).toBe(3);
    expect(moveIndex(order, shown, "browser", 2)).toBe(2);
    expect(moveIndex(order, shown, "activity", 1)).toBe(1);
  });
});
