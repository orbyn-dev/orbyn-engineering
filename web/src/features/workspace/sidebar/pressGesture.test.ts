import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DRAG_DISTANCE, trackPress } from "./pressGesture";

type Point = { clientX?: number; clientY?: number; key?: string };

/** jsdom has no PointerEvent, so an Event carries the pointer fields the handlers read. */
const fire = (target: EventTarget, type: string, point: Point = {}) => {
  const event = new Event(type, { bubbles: true, cancelable: true });
  Object.assign(event, point);
  target.dispatchEvent(event);
  return event;
};

const handlers = () => ({
  onStart: vi.fn(),
  onMove: vi.fn(),
  onEnd: vi.fn(),
  onCancel: vi.fn(),
});

describe("trackPress", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("keeps a press under the drag distance a click: no start, no move, no end", () => {
    const press = handlers();
    trackPress({ clientX: 10, clientY: 10 }, press);
    fire(window, "pointermove", { clientX: 10 + DRAG_DISTANCE - 1, clientY: 10 });
    expect(press.onStart).not.toHaveBeenCalled();
    expect(press.onMove).not.toHaveBeenCalled();
    const up = fire(window, "pointerup", { clientX: 10, clientY: 10 });
    expect(press.onEnd).not.toHaveBeenCalled();
    // A short press is still an ordinary click on the row.
    const click = fire(window, "click");
    expect(click.defaultPrevented).toBe(false);
    expect(up.defaultPrevented).toBe(false);
  });

  it("becomes a drag at the drag distance and follows the pointer until it is released", () => {
    const press = handlers();
    trackPress({ clientX: 10, clientY: 10 }, press);
    fire(window, "pointermove", { clientX: 10 + DRAG_DISTANCE, clientY: 10 });
    expect(press.onStart).toHaveBeenCalledTimes(1);
    expect(press.onMove).toHaveBeenLastCalledWith(10);
    fire(window, "pointermove", { clientX: 40, clientY: 65 });
    expect(press.onStart).toHaveBeenCalledTimes(1);
    expect(press.onMove).toHaveBeenLastCalledWith(65);
    expect(press.onMove).toHaveBeenCalledTimes(2);
    fire(window, "pointerup", { clientX: 41, clientY: 70 });
    expect(press.onEnd).toHaveBeenCalledWith({ x: 41, y: 70 });
    expect(press.onCancel).not.toHaveBeenCalled();
  });

  it("swallows the click that ends a drag once, then lets the next click through", () => {
    const press = handlers();
    trackPress({ clientX: 10, clientY: 10 }, press);
    fire(window, "pointermove", { clientX: 10, clientY: 40 });
    fire(window, "pointerup", { clientX: 10, clientY: 40 });
    const ending = fire(window, "click");
    expect(ending.defaultPrevented).toBe(true);
    // The swallow listener was added for this one click only.
    vi.advanceTimersByTime(0);
    const next = fire(window, "click");
    expect(next.defaultPrevented).toBe(false);
  });

  it("stops following the pointer and listening after the release", () => {
    const press = handlers();
    trackPress({ clientX: 10, clientY: 10 }, press);
    fire(window, "pointermove", { clientX: 10, clientY: 40 });
    fire(window, "pointerup", { clientX: 10, clientY: 40 });
    fire(window, "pointermove", { clientX: 10, clientY: 80 });
    fire(window, "pointercancel");
    fire(window, "keydown", { key: "Escape" });
    expect(press.onStart).toHaveBeenCalledTimes(1);
    expect(press.onMove).toHaveBeenCalledTimes(1);
    expect(press.onEnd).toHaveBeenCalledTimes(1);
    expect(press.onCancel).not.toHaveBeenCalled();
  });

  it("cancels a drag on Escape before the pointer goes up, and stops the key from reaching the page", () => {
    const press = handlers();
    const onDocument = vi.fn();
    document.addEventListener("keydown", onDocument);
    try {
      trackPress({ clientX: 10, clientY: 10 }, press);
      fire(window, "pointermove", { clientX: 10, clientY: 30 });
      const escape = fire(window, "keydown", { key: "Escape" });
      expect(escape.defaultPrevented).toBe(false);
      expect(press.onCancel).toHaveBeenCalledTimes(1);
      expect(press.onEnd).not.toHaveBeenCalled();
      // The key listener runs in the capture phase and stops the page's own Escape handling.
      expect(onDocument).not.toHaveBeenCalled();
      // The click that ends the cancelled drag is still swallowed: it was a drag, not a press on a row.
      expect(fire(window, "click").defaultPrevented).toBe(true);
    } finally {
      document.removeEventListener("keydown", onDocument);
    }
  });

  it("leaves Escape alone while the press is still a click", () => {
    const press = handlers();
    trackPress({ clientX: 10, clientY: 10 }, press);
    fire(window, "pointermove", { clientX: 10, clientY: 12 });
    fire(window, "keydown", { key: "Escape" });
    expect(press.onCancel).not.toHaveBeenCalled();
    expect(press.onStart).not.toHaveBeenCalled();
    fire(window, "pointerup");
    expect(press.onEnd).not.toHaveBeenCalled();
  });

  it("cancels a drag when the browser reports pointercancel", () => {
    const press = handlers();
    trackPress({ clientX: 10, clientY: 10 }, press);
    fire(window, "pointermove", { clientX: 10, clientY: 20 });
    fire(window, "pointercancel");
    expect(press.onCancel).toHaveBeenCalledTimes(1);
    expect(press.onEnd).not.toHaveBeenCalled();
  });

  it("ends a press that is cancelled before it becomes a drag, without telling the row it was a drag", () => {
    const press = handlers();
    trackPress({ clientX: 10, clientY: 10 }, press);
    fire(window, "pointercancel");
    expect(press.onCancel).not.toHaveBeenCalled();
    expect(press.onEnd).not.toHaveBeenCalled();
    // A cancelled press stops following the pointer too.
    fire(window, "pointermove", { clientX: 10, clientY: 30 });
    expect(press.onStart).not.toHaveBeenCalled();
    expect(press.onMove).not.toHaveBeenCalled();
  });
});
