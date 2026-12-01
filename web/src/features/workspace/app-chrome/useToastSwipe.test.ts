import { act, renderHook } from "@testing-library/react";
import type { PointerEvent as ReactPointerEvent } from "react";
import { describe, expect, it, vi } from "vitest";
import { useToastSwipe } from "./useToastSwipe";

type PointerInit = {
  button?: number;
  isPrimary?: boolean;
  pointerId?: number;
  clientX?: number;
  clientY?: number;
  target?: EventTarget | null;
};

interface ToastBox {
  element: HTMLDivElement;
  captured: number[];
  released: number[];
  setHasCapture(value: boolean): void;
}

/** jsdom has no pointer capture; the box records what the hook takes and gives back. */
function box(width = 400, height = 200): ToastBox {
  const element = document.createElement("div");
  element.getBoundingClientRect = () =>
    ({ width, height, left: 0, top: 0, right: width, bottom: height, x: 0, y: 0, toJSON: () => ({}) }) as DOMRect;
  const captured: number[] = [];
  const released: number[] = [];
  let has = true;
  element.setPointerCapture = (pointerId) => {
    captured.push(pointerId);
  };
  element.hasPointerCapture = () => has;
  element.releasePointerCapture = (pointerId) => {
    released.push(pointerId);
  };
  return { element, captured, released, setHasCapture: (value) => { has = value; } };
}

function pointer(currentTarget: HTMLDivElement, init: PointerInit = {}) {
  const preventDefault = vi.fn();
  const event = {
    button: 0,
    isPrimary: true,
    pointerId: 1,
    clientX: 0,
    clientY: 0,
    target: currentTarget,
    currentTarget,
    preventDefault,
    ...init,
  } as unknown as ReactPointerEvent<HTMLDivElement>;
  return { event, preventDefault };
}

const horizontal = (target: ToastBox, x: number, y = 100, pointerId = 1) =>
  pointer(target.element, { clientX: x, clientY: y, pointerId });

describe("useToastSwipe", () => {
  it("starts at rest, follows a horizontal drag, and keeps a short one open", () => {
    const dismiss = vi.fn();
    const { result } = renderHook(() => useToastSwipe(dismiss));
    const target = box();
    expect(result.current.style.translate).toBe("0px 0px");
    expect(result.current.style.opacity).toBe(1);
    expect(result.current.style.transition).toBeUndefined();
    expect(result.current.style.touchAction).toBe("none");

    const down = horizontal(target, 100);
    act(() => result.current.onPointerDown(down.event));
    expect(target.captured).toEqual([1]);

    const small = pointer(target.element, { clientX: 105, clientY: 104 });
    act(() => result.current.onPointerMove(small.event));
    expect(small.preventDefault).not.toHaveBeenCalled();
    expect(result.current.style.translate).toBe("0px 0px");

    const move = horizontal(target, 130, 105);
    act(() => result.current.onPointerMove(move.event));
    expect(move.preventDefault).toHaveBeenCalledTimes(1);
    expect(result.current.style.translate).toBe("30px 0px");
    expect(result.current.style.transition).toBe("none");
    expect(result.current.style.opacity).toBeCloseTo(0.9);

    act(() => result.current.onPointerUp(horizontal(target, 130, 105).event));
    expect(target.released).toEqual([1]);
    expect(dismiss).not.toHaveBeenCalled();
    expect(result.current.style.translate).toBe("0px 0px");
    expect(result.current.style.opacity).toBe(1);
    expect(result.current.style.transition).toBeUndefined();
  });

  it("locks to the first axis that passes the slop", () => {
    const dismiss = vi.fn();
    const { result } = renderHook(() => useToastSwipe(dismiss));
    const target = box();
    act(() => result.current.onPointerDown(horizontal(target, 100).event));

    const down = pointer(target.element, { clientX: 102, clientY: 140 });
    act(() => result.current.onPointerMove(down.event));
    expect(down.preventDefault).toHaveBeenCalledTimes(1);
    expect(result.current.style.translate).toBe("0px 40px");
    expect(result.current.style.opacity).toBeCloseTo(1 - 40 / 300);

    const sideways = pointer(target.element, { clientX: 200, clientY: 130 });
    act(() => result.current.onPointerMove(sideways.event));
    expect(result.current.style.translate).toBe("0px 30px");
    expect(result.current.style.opacity).toBeCloseTo(1 - 30 / 300);

    act(() => result.current.onPointerUp(pointer(target.element, { clientX: 200, clientY: 130 }).event));
    expect(dismiss).not.toHaveBeenCalled();
  });

  it("closes at 35% of the row, capped at 96px, and resets afterwards", () => {
    const dismiss = vi.fn();
    const { result } = renderHook(() => useToastSwipe(dismiss));
    const target = box(400, 200);
    act(() => result.current.onPointerDown(horizontal(target, 100).event));
    act(() => result.current.onPointerMove(horizontal(target, 195).event));
    act(() => result.current.onPointerUp(horizontal(target, 195).event));
    expect(dismiss).not.toHaveBeenCalled();

    act(() => result.current.onPointerDown(horizontal(target, 100).event));
    act(() => result.current.onPointerMove(horizontal(target, 196).event));
    act(() => result.current.onPointerUp(horizontal(target, 196).event));
    expect(dismiss).toHaveBeenCalledTimes(1);
  });

  it("uses a narrower row's own 35% threshold", () => {
    const dismiss = vi.fn();
    const { result } = renderHook(() => useToastSwipe(dismiss));
    const target = box(200, 200);
    act(() => result.current.onPointerDown(horizontal(target, 100).event));
    act(() => result.current.onPointerMove(horizontal(target, 180).event));
    act(() => result.current.onPointerUp(horizontal(target, 180).event));
    expect(dismiss).toHaveBeenCalledTimes(1);
  });

  it("dismisses downward against the row's height", () => {
    const dismiss = vi.fn();
    const { result } = renderHook(() => useToastSwipe(dismiss));
    const target = box(400, 100);
    act(() => result.current.onPointerDown(horizontal(target, 100).event));
    act(() => result.current.onPointerMove(pointer(target.element, { clientX: 101, clientY: 140 }).event));
    expect(result.current.style.translate).toBe("0px 40px");
    act(() => result.current.onPointerUp(pointer(target.element, { clientX: 101, clientY: 140 }).event));
    expect(dismiss).toHaveBeenCalledTimes(1);
  });

  it("ignores other buttons, secondary pointers, and presses on controls", () => {
    const dismiss = vi.fn();
    const { result } = renderHook(() => useToastSwipe(dismiss));
    const target = box();
    act(() => result.current.onPointerDown(pointer(target.element, { button: 1 }).event));
    act(() => result.current.onPointerDown(pointer(target.element, { isPrimary: false }).event));
    const button = document.createElement("button");
    target.element.append(button);
    act(() => result.current.onPointerDown(pointer(target.element, { target: button }).event));
    expect(target.captured).toEqual([]);

    act(() => result.current.onPointerMove(horizontal(target, 200).event));
    expect(result.current.style.translate).toBe("0px 0px");
    act(() => result.current.onPointerUp(horizontal(target, 200).event));
    expect(dismiss).not.toHaveBeenCalled();
    expect(target.released).toEqual([]);
  });

  it("tracks only the pointer that went down", () => {
    const dismiss = vi.fn();
    const { result } = renderHook(() => useToastSwipe(dismiss));
    const target = box();
    act(() => result.current.onPointerDown(horizontal(target, 100, 100, 1).event));
    act(() => result.current.onPointerMove(horizontal(target, 220, 100, 2).event));
    expect(result.current.style.translate).toBe("0px 0px");
    act(() => result.current.onPointerUp(horizontal(target, 220, 100, 2).event));
    expect(dismiss).not.toHaveBeenCalled();
    expect(target.released).toEqual([]);

    act(() => result.current.onPointerMove(horizontal(target, 230, 100, 1).event));
    expect(result.current.style.translate).toBe("130px 0px");
    act(() => result.current.onPointerUp(horizontal(target, 230, 100, 1).event));
    expect(dismiss).toHaveBeenCalledTimes(1);
    expect(target.released).toEqual([1]);
  });

  it("cancels a drag on pointercancel and lost capture", () => {
    const dismiss = vi.fn();
    const { result } = renderHook(() => useToastSwipe(dismiss));
    const target = box();
    act(() => result.current.onPointerDown(horizontal(target, 100).event));
    act(() => result.current.onPointerMove(horizontal(target, 140).event));
    act(() => result.current.onPointerCancel());
    expect(result.current.style.translate).toBe("0px 0px");
    expect(dismiss).not.toHaveBeenCalled();
    act(() => result.current.onPointerMove(horizontal(target, 200).event));
    expect(result.current.style.translate).toBe("0px 0px");

    act(() => result.current.onPointerDown(horizontal(target, 100).event));
    act(() => result.current.onPointerMove(horizontal(target, 140).event));
    act(() => result.current.onLostPointerCapture());
    expect(result.current.style.translate).toBe("0px 0px");
    expect(dismiss).not.toHaveBeenCalled();
  });

  it("fades no further than 15% and ignores movement backwards", () => {
    const dismiss = vi.fn();
    const { result } = renderHook(() => useToastSwipe(dismiss));
    const target = box(800, 300);
    act(() => result.current.onPointerDown(horizontal(target, 300).event));
    act(() => result.current.onPointerMove(horizontal(target, 100).event));
    expect(result.current.style.translate).toBe("0px 0px");
    act(() => result.current.onPointerMove(horizontal(target, 560).event));
    expect(result.current.style.translate).toBe("260px 0px");
    expect(result.current.style.opacity).toBe(0.15);
  });

  it("does not release a capture it no longer has", () => {
    const dismiss = vi.fn();
    const { result } = renderHook(() => useToastSwipe(dismiss));
    const target = box();
    act(() => result.current.onPointerDown(horizontal(target, 100).event));
    act(() => result.current.onPointerMove(horizontal(target, 110).event));
    target.setHasCapture(false);
    act(() => result.current.onPointerUp(horizontal(target, 110).event));
    expect(target.released).toEqual([]);
    expect(dismiss).not.toHaveBeenCalled();
  });
});
