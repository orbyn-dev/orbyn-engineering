import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { PointChatWindow } from "./PointChatWindow";
import type { PointChatView } from "./model";

const SAMPLE_PNG = "data:image/png;base64,iVBORw0KGgo=";

const baseView: PointChatView = {
  phase: "edit",
  picks: [{ label: "Selection 1" }],
  selected: 0,
  destinations: [{ label: "Billing › Export bug · Solo", notice: "Local until Send" }],
};

afterEach(() => {
  cleanup();
  document.documentElement.style.zoom = "";
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function box(x: number, y: number, width: number, height: number): DOMRect {
  return { x, y, left: x, top: y, width, height, right: x + width, bottom: y + height, toJSON: () => ({}) };
}

function setupPreviewLayout(
  container: HTMLElement,
  width: number,
  height: number,
  getDoneTop: () => number,
  scale = 1,
) {
  const scroller = container.querySelector<HTMLElement>(".pc-window");
  if (!scroller) throw new Error("Missing .pc-window container");
  Object.defineProperty(scroller, "clientHeight", { configurable: true, value: height / scale });
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    if (this === scroller) return box(0, 0, width, height);
    if (this.dataset.initial !== undefined) {
      return box(width - 69 * scale, (getDoneTop() - scroller.scrollTop) * scale, 55 * scale, 33 * scale);
    }
    if (this.tagName === "TEXTAREA") {
      return box(14 * scale, (56 - scroller.scrollTop) * scale, width - 28 * scale, 54 * scale);
    }
    return box(0, 0, 0, 0);
  });
  const scrollSpy = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(function (this: Element) {
    if (!(this instanceof HTMLElement)) return;
    const rect = this.getBoundingClientRect();
    if (rect.height <= 0) return;
    const margin = 12 * scale;
    if (rect.bottom + margin > height) scroller.scrollTop += (rect.bottom + margin - height) / scale;
    else if (rect.top - margin < 0) scroller.scrollTop = Math.max(0, scroller.scrollTop + (rect.top - margin) / scale);
  });
  return { scroller, scrollSpy };
}

it.each([
  { mode: "keyboard" as const, kind: "image+text" as const, width: 390, height: 260, doneTop: 302, fits: false },
  { mode: "pointer" as const, kind: "image+text" as const, width: 390, height: 260, doneTop: 302, fits: false },
  { mode: "keyboard" as const, kind: "image-only" as const, width: 390, height: 260, doneTop: 273, fits: false },
  { mode: "pointer" as const, kind: "image-only" as const, width: 390, height: 260, doneTop: 273, fits: false },
  { mode: "keyboard" as const, kind: "fallback-icon" as const, width: 390, height: 260, doneTop: 83, fits: true },
  { mode: "pointer" as const, kind: "fallback-icon" as const, width: 390, height: 260, doneTop: 83, fits: true },
  { mode: "keyboard" as const, kind: "image+text" as const, width: 390, height: 480, doneTop: 302, fits: true },
  { mode: "pointer" as const, kind: "image+text" as const, width: 420, height: 480, doneTop: 302, fits: true },
  { mode: "keyboard" as const, kind: "image-only" as const, width: 390, height: 480, doneTop: 273, fits: true },
  { mode: "pointer" as const, kind: "fallback-icon" as const, width: 420, height: 480, doneTop: 83, fits: true },
])("UX-625 ($mode, $kind, $width×$height): reveals Done only when outside view and preserves Shift+Tab and Escape", async ({ mode, kind, width, height, doneTop, fits }) => {
  const user = userEvent.setup();
  let receive!: (event: unknown) => void;
  vi.stubGlobal("__TAURI_INTERNALS__", {
    invoke: vi.fn().mockResolvedValue(undefined),
    unregisterCallback: vi.fn(),
    transformCallback(handler: typeof receive) { receive = handler; return 1; },
  });
  const pick = kind === "image+text"
    ? { label: "Selection 1", image: SAMPLE_PNG, text: "Row 42" }
    : kind === "image-only"
      ? { label: "Selection 1", image: SAMPLE_PNG }
      : { label: "Selection 1" };
  const { container } = render(<PointChatWindow session={`ux625-${mode}-${kind}-${width}x${height}`} />);
  act(() => receive({ index: 0, message: { ...baseView, picks: [pick] } }));

  const { scroller, scrollSpy } = setupPreviewLayout(container, width, height, () => doneTop);
  const question = screen.getByLabelText("Question");
  await user.type(question, "Compare sample totals.");
  if (fits) scroller.scrollTop = 12;
  scrollSpy.mockClear();

  const trigger = screen.getByRole("button", { name: "Selection 1" });
  if (mode === "keyboard") {
    trigger.focus();
    await user.keyboard("{Enter}");
  } else {
    await user.click(trigger);
  }

  const done = screen.getByRole("button", { name: "Done" });
  expect(done).toHaveFocus();
  if (fits) {
    expect(scrollSpy).not.toHaveBeenCalled();
    expect(scroller.scrollTop).toBe(12);
  } else {
    expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest" });
    expect(scrollSpy.mock.instances).toContain(done);
    expect(done.getBoundingClientRect().bottom).toBeLessThanOrEqual(height);
    expect(scroller.scrollTop).toBeGreaterThan(0);
  }

  await user.tab({ shift: true });
  expect(screen.getByRole("button", { name: "Remove" })).toHaveFocus();

  await user.keyboard("{Escape}");
  const editor = screen.getByLabelText("Question");
  expect(editor).toHaveFocus();
  expect(editor).toHaveValue("Compare sample totals.");
  expect(editor.getBoundingClientRect().top).toBeGreaterThanOrEqual(0);
});

it("UX-625 (zoom 1.25): preserves scroll inside the bottom 20% of a zoomed 390×480 panel and reveals overflow", async () => {
  const user = userEvent.setup();
  let receive!: (event: unknown) => void;
  vi.stubGlobal("__TAURI_INTERNALS__", {
    invoke: vi.fn().mockResolvedValue(undefined),
    unregisterCallback: vi.fn(),
    transformCallback(handler: typeof receive) { receive = handler; return 1; },
  });
  document.documentElement.style.zoom = "1.25";
  const picks = [{ label: "Selection 1", image: SAMPLE_PNG, text: "Row 42" }];
  const { container } = render(<PointChatWindow session="ux625-zoom-125" />);
  act(() => receive({ index: 0, message: { ...baseView, picks } }));

  // Local y=330..363 (with scrollTop=10) scales to y=400..441.25 (inside bottom 20% of 480px viewport, > 384 local px).
  let doneTop = 330;
  const { scroller, scrollSpy } = setupPreviewLayout(container, 390, 480, () => doneTop, 1.25);
  scroller.scrollTop = 10;
  scrollSpy.mockClear();

  await user.click(screen.getByRole("button", { name: "Selection 1" }));
  const done = screen.getByRole("button", { name: "Done" });
  expect(done).toHaveFocus();
  expect(scrollSpy).not.toHaveBeenCalled();
  expect(scroller.scrollTop).toBe(10);

  await user.click(done);
  doneTop = 390; // Scales to y=487.5..528.75, overflowing the 480px zoomed scrollport.
  scrollSpy.mockClear();
  await user.click(screen.getByRole("button", { name: "Selection 1" }));
  const reopenedDone = screen.getByRole("button", { name: "Done" });
  expect(reopenedDone).toHaveFocus();
  expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest" });
  expect(scrollSpy.mock.instances).toContain(reopenedDone);
  expect(reopenedDone.getBoundingClientRect().bottom).toBeLessThanOrEqual(480);
});

it("UX-625: reveals pushed footer on pending busy edit, async image load, Done close, and selection recovery", async () => {
  const user = userEvent.setup();
  let receive!: (event: unknown) => void;
  vi.stubGlobal("__TAURI_INTERNALS__", {
    invoke: vi.fn().mockResolvedValue(undefined),
    unregisterCallback: vi.fn(),
    transformCallback(handler: typeof receive) { receive = handler; return 1; },
  });
  const picks = [{ label: "Mapping", image: SAMPLE_PNG, text: "Currency" }];
  const { container } = render(<PointChatWindow session="ux625-async-and-busy" />);
  act(() => receive({ index: 0, message: { ...baseView, picks } }));

  let doneTop = 83;
  const { scroller, scrollSpy } = setupPreviewLayout(container, 390, 260, () => doneTop);
  await user.type(screen.getByLabelText("Question"), "Compare sample totals.");
  scrollSpy.mockClear();

  await user.click(screen.getByRole("button", { name: "Mapping" }));
  const done = screen.getByRole("button", { name: "Done" });
  expect(done).toHaveFocus();
  expect(scrollSpy).not.toHaveBeenCalled();

  doneTop = 302;
  fireEvent.load(screen.getByRole("img", { name: "Mapping" }));
  expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest" });
  expect(done.getBoundingClientRect().bottom).toBeLessThanOrEqual(260);

  // Reset scroll to test pending busy status pushing footer below 260px (y=243..276).
  scroller.scrollTop = 0;
  doneTop = 243;
  scrollSpy.mockClear();
  await user.click(screen.getByRole("button", { name: "Remove text" }));
  expect(screen.getByRole("status")).toHaveTextContent("Updating selection…");
  expect(done).not.toHaveFocus();
  expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest" });
  expect(scrollSpy.mock.instances).toContain(done);
  expect(done.getBoundingClientRect().bottom).toBeLessThanOrEqual(260);

  doneTop = 213;
  act(() => receive({ index: 1, message: { ...baseView, picks, includeText: false } }));
  expect(done).toHaveFocus();

  await user.click(done);
  expect(screen.getByLabelText("Question")).toHaveFocus();
  expect(screen.getByLabelText("Question")).toHaveValue("Compare sample totals.");

  await user.click(screen.getByRole("button", { name: "Add another" }));
  const panel = screen.getByRole("main");
  panel.focus();
  panel.blur();
  act(() => receive({ index: 2, message: { ...baseView, picks: [...picks, { label: "Totals" }] } }));
  expect(screen.getByLabelText("Question")).toHaveFocus();
  expect(screen.getByLabelText("Question")).toHaveValue("Compare sample totals.");
});
