import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { useRef } from "react";
import { useUi } from "../../../../product/state/ui";
import { usePanelOverlayTop } from "./usePanelOverlayTop";

const OriginalResizeObserver = globalThis.ResizeObserver;

function Harness({ headerKey, active }: { headerKey: string | null; active: boolean }) {
  const layoutRef = useRef<HTMLDivElement>(null);
  usePanelOverlayTop(layoutRef, headerKey, active);
  return (
    <div className="thread-layout" ref={layoutRef} data-testid="layout">
      <section className="thread-main">
        <header className="topbar" data-testid="header" />
      </section>
    </div>
  );
}

afterEach(() => {
  cleanup();
  globalThis.ResizeObserver = OriginalResizeObserver;
  document.documentElement.style.removeProperty("zoom");
  useUi.setState((state) => ({ typography: { ...state.typography, uiSize: 16 } }));
});

describe("usePanelOverlayTop (UX-519)", () => {
  it("tracks wrapped header heights across 600–899 px and clears when inactive", () => {
    let triggerResize: (() => void) | null = null;
    globalThis.ResizeObserver = class {
      constructor(cb: ResizeObserverCallback) {
        triggerResize = () => cb([], this as unknown as ResizeObserver);
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    };

    let layoutTop = 0;
    let headerHeight = 107.546875;
    const rect = (top: number, height: number): DOMRect =>
      ({ top, bottom: top + height, height, left: 0, right: 604, width: 604, x: 0, y: top, toJSON: () => ({}) }) as DOMRect;

    const { getByTestId, rerender } = render(<Harness headerKey="p1:t1" active />);
    const layout = getByTestId("layout");
    const header = getByTestId("header");
    layout.getBoundingClientRect = () => rect(layoutTop, 760);
    header.getBoundingClientRect = () => rect(layoutTop, headerHeight);

    act(() => triggerResize?.());
    expect(layout.style.getPropertyValue("--panel-overlay-top")).toBe("107.55px");

    headerHeight = 66.546875;
    act(() => triggerResize?.());
    expect(layout.style.getPropertyValue("--panel-overlay-top")).toBe("66.55px");

    layoutTop = 44;
    headerHeight = 56;
    act(() => triggerResize?.());
    expect(layout.style.getPropertyValue("--panel-overlay-top")).toBe("56px");

    rerender(<Harness headerKey="p1:t1" active={false} />);
    expect(layout.style.getPropertyValue("--panel-overlay-top")).toBe("");
  });

  it("unscales viewport rects to local CSS pixels across zoom 0.85, 1, and 1.25 without ResizeObserver", async () => {
    let activeZoom = 1;
    let localHeight = 107.546875;
    const rect = (top: number, height: number): DOMRect =>
      ({
        top: top * activeZoom,
        bottom: (top + height) * activeZoom,
        height: height * activeZoom,
        left: 0,
        right: 768 * activeZoom,
        width: 768 * activeZoom,
        x: 0,
        y: top * activeZoom,
        toJSON: () => ({}),
      }) as DOMRect;

    const { getByTestId } = render(<Harness headerKey="p1:t1" active />);
    const layout = getByTestId("layout");
    const header = getByTestId("header");
    layout.getBoundingClientRect = () => rect(0, 760);
    header.getBoundingClientRect = () => rect(0, localHeight);

    for (const [zoom, uiSize, height, expected] of [
      [1.25, 20, 107.546875, "107.55px"],
      [0.85, 14, 107.546875, "107.55px"],
      [1, 16, 66.546875, "66.55px"],
    ] as const) {
      act(() => {
        activeZoom = zoom;
        localHeight = height;
        document.documentElement.style.setProperty("zoom", zoom === 1 ? "" : String(zoom));
        useUi.setState((state) => ({ typography: { ...state.typography, uiSize } }));
      });
      await waitFor(() => expect(layout.style.getPropertyValue("--panel-overlay-top")).toBe(expected));
    }
  });

  it("wires overlay panel and scrim to --panel-overlay-top in thread-panels.css", () => {
    const css = readFileSync(resolve(process.cwd(), "src/styles/thread-panels.css"), "utf8");
    expect(css).toMatch(/\.context-scrim\s*\{[^}]*inset:\s*var\(--panel-overlay-top\)\s+0\s+0\s+0;/s);
    expect(css).toMatch(/\.context\[data-mode="overlay"\]:not\(\[data-maximized\]\)\s*\{[^}]*top:\s*var\(--panel-overlay-top\);/s);
  });
});
