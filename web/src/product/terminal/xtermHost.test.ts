import { act } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  mountXtermHost,
  resolvedTerminalFontFamily,
  terminalSearchMarks,
  terminalTheme,
  type XtermModules,
} from "./index";

class FakeTerminal {
  static instances: FakeTerminal[] = [];
  cols = 80;
  rows = 24;
  options: Record<string, unknown>;
  disposed = 0;
  openedInto: HTMLElement | null = null;
  addons: unknown[] = [];
  constructor(options: Record<string, unknown>) {
    this.options = options;
    FakeTerminal.instances.push(this);
  }
  loadAddon(addon: unknown) {
    this.addons.push(addon);
  }
  attachCustomKeyEventHandler() {}
  open(element: HTMLElement) {
    this.openedInto = element;
  }
  dispose() {
    this.disposed += 1;
  }
}

class FakeFitAddon {
  static instances: FakeFitAddon[] = [];
  fits = 0;
  constructor() {
    FakeFitAddon.instances.push(this);
  }
  fit() {
    this.fits += 1;
  }
}

class FakeSearchAddon {
  static instances: FakeSearchAddon[] = [];
  nextCalls: string[] = [];
  prevCalls: string[] = [];
  clears = 0;
  disposedSubs = 0;
  private listener: ((event: { resultIndex: number; resultCount: number }) => void) | null = null;
  constructor() {
    FakeSearchAddon.instances.push(this);
  }
  findNext(text: string) {
    this.nextCalls.push(text);
  }
  findPrevious(text: string) {
    this.prevCalls.push(text);
  }
  clearDecorations() {
    this.clears += 1;
  }
  onDidChangeResults(listener: (event: { resultIndex: number; resultCount: number }) => void) {
    this.listener = listener;
    return {
      dispose: () => {
        this.disposedSubs += 1;
        this.listener = null;
      },
    };
  }
  emit(resultIndex: number, resultCount: number) {
    this.listener?.({ resultIndex, resultCount });
  }
}

class FakeResizeObserver {
  static instances: FakeResizeObserver[] = [];
  disconnected = 0;
  observed: Element[] = [];
  constructor(private readonly callback: ResizeObserverCallback) {
    FakeResizeObserver.instances.push(this);
  }
  observe(target: Element) {
    this.observed.push(target);
  }
  unobserve() {}
  disconnect() {
    this.disconnected += 1;
  }
  fire() {
    this.callback([], this as unknown as ResizeObserver);
  }
}

const modules = {
  Terminal: FakeTerminal,
  FitAddon: FakeFitAddon,
  SearchAddon: FakeSearchAddon,
} as unknown as XtermModules;

function makeBox(width: number, height: number): HTMLDivElement {
  const el = document.createElement("div");
  Object.defineProperty(el, "clientWidth", { configurable: true, get: () => width });
  Object.defineProperty(el, "clientHeight", { configurable: true, get: () => height });
  document.body.append(el);
  return el;
}

describe("product/terminal xtermHost & theme", () => {
  const pendingFrames = new Map<number, FrameRequestCallback>();
  let nextFrame = 1;

  beforeEach(() => {
    FakeTerminal.instances.length = 0;
    FakeFitAddon.instances.length = 0;
    FakeSearchAddon.instances.length = 0;
    FakeResizeObserver.instances.length = 0;
    pendingFrames.clear();
    nextFrame = 1;

    vi.stubGlobal("ResizeObserver", FakeResizeObserver);
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      const id = nextFrame++;
      pendingFrames.set(id, cb);
      return id;
    });
    vi.stubGlobal("cancelAnimationFrame", (id: number) => {
      pendingFrames.delete(id);
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    document.body.innerHTML = "";
    document.documentElement.removeAttribute("data-theme");
    document.documentElement.removeAttribute("data-preset");
    document.documentElement.style.removeProperty("--color-background");
    document.documentElement.style.removeProperty("--font-mono");
    Reflect.deleteProperty(document, "fonts");
  });

  const flushFrames = () => {
    const callbacks = [...pendingFrames.values()];
    pendingFrames.clear();
    for (const cb of callbacks) cb(0);
  };

  it("resolves Light / Dark / Dim terminal surfaces and opaque search marks", () => {
    document.documentElement.style.setProperty("--color-background", "#ffffff");
    expect(terminalTheme().background).toBe("#ffffff");
    expect(terminalSearchMarks().matchBackground).toMatch(/^#[0-9a-f]{6}$/i);

    document.documentElement.setAttribute("data-theme", "dark");
    document.documentElement.style.setProperty("--color-background", "#0a0a0a");
    expect(terminalTheme().background).toBe("#0a0a0a");
    expect(terminalSearchMarks().activeMatchBorder).toMatch(/^#[0-9a-f]{6}$/i);

    document.documentElement.setAttribute("data-preset", "dim");
    document.documentElement.style.setProperty("--color-background", "#161616");
    expect(terminalTheme().background).toBe("#161616");
  });

  it("resolves font family from explicit preference, CSS token, or fallback", () => {
    expect(resolvedTerminalFontFamily("  Berkeley Mono  ")).toBe("Berkeley Mono");
    document.documentElement.style.setProperty("--font-mono", "Fira Code, monospace");
    expect(resolvedTerminalFontFamily("")).toBe("Fira Code, monospace");
    document.documentElement.style.removeProperty("--font-mono");
    expect(resolvedTerminalFontFamily("")).toContain("JetBrains Mono");
  });

  it("guards fit() on non-zero geometry and debounces ResizeObserver via rAF", () => {
    let width = 0;
    let height = 0;
    const outer = document.createElement("div");
    Object.defineProperty(outer, "clientWidth", { configurable: true, get: () => width });
    Object.defineProperty(outer, "clientHeight", { configurable: true, get: () => height });
    const inner = makeBox(0, 0);
    outer.append(inner);
    document.body.append(outer);

    const onFit = vi.fn();
    const host = mountXtermHost({
      modules,
      mountElement: inner,
      observeElement: outer,
      onFit,
    });
    const fitAddon = FakeFitAddon.instances[0]!;
    expect(FakeResizeObserver.instances[0]!.observed).toEqual([outer]);
    expect(FakeTerminal.instances[0]!.openedInto).toBe(inner);

    // Zero-size container must not trigger FitAddon.
    host.fit();
    FakeResizeObserver.instances[0]!.fire();
    flushFrames();
    expect(fitAddon.fits).toBe(0);
    expect(onFit).not.toHaveBeenCalled();

    // Coalesce multiple resize events into a single fit once visible with non-zero dimensions.
    width = 640;
    height = 320;
    FakeResizeObserver.instances[0]!.fire();
    FakeResizeObserver.instances[0]!.fire();
    expect(fitAddon.fits).toBe(0);
    flushFrames();
    expect(fitAddon.fits).toBe(1);
    expect(onFit).toHaveBeenCalledWith(80, 24);

    host.dispose();
  });

  it("waits for document.fonts.ready when waitForFonts is true", async () => {
    let resolveFonts!: () => void;
    const fontsReady = new Promise<void>((resolve) => {
      resolveFonts = resolve;
    });
    Object.defineProperty(document, "fonts", { configurable: true, value: { ready: fontsReady } });

    const el = makeBox(500, 240);
    const host = mountXtermHost({ modules, mountElement: el, waitForFonts: true });
    const fitAddon = FakeFitAddon.instances[0]!;

    expect(host.isFontsReady()).toBe(false);
    host.fit();
    expect(fitAddon.fits).toBe(0);

    await act(async () => {
      resolveFonts();
      await fontsReady;
    });
    expect(host.isFontsReady()).toBe(true);
    expect(fitAddon.fits).toBe(1);

    host.dispose();
  });

  it("aborts cleanly if disposed before document.fonts.ready resolves", async () => {
    let resolveFonts!: () => void;
    const fontsReady = new Promise<void>((resolve) => {
      resolveFonts = resolve;
    });
    Object.defineProperty(document, "fonts", { configurable: true, value: { ready: fontsReady } });
    const host = mountXtermHost({ modules, mountElement: makeBox(500, 240), waitForFonts: true });
    host.dispose();
    await act(async () => {
      resolveFonts();
      await fontsReady;
    });
    expect(FakeFitAddon.instances[0]!.fits).toBe(0);
    expect(host.isFontsReady()).toBe(false);
  });

  it("releases the terminal and theme subscription if opening the renderer fails", () => {
    const failure = new Error("renderer unavailable");
    const open = vi.spyOn(FakeTerminal.prototype, "open").mockImplementationOnce(() => { throw failure; });
    const disconnect = vi.spyOn(MutationObserver.prototype, "disconnect");
    try {
      expect(() => mountXtermHost({ modules, mountElement: makeBox(500, 240) })).toThrow(failure);
      expect(FakeTerminal.instances[0]!.disposed).toBe(1);
      expect(pendingFrames.size).toBe(0);
      expect(disconnect).toHaveBeenCalledOnce();
    } finally {
      open.mockRestore();
      disconnect.mockRestore();
    }
  });

  it("disconnects resize observation when the first synchronous fit throws", () => {
    Object.defineProperty(document, "fonts", { configurable: true, value: undefined });
    const onFit = () => { throw new Error("fit failed"); };
    expect(() => mountXtermHost({
      modules, mountElement: makeBox(500, 240), waitForFonts: true, onFit,
    })).toThrow("fit failed");
    expect(FakeTerminal.instances[0]!.disposed).toBe(1);
    expect(FakeResizeObserver.instances[0]!.disconnected).toBe(1);
    expect(pendingFrames.size).toBe(0);
  });

  it("updates theme on root attribute mutations and cleanly disposes everything once", async () => {
    const el = makeBox(500, 240);
    const host = mountXtermHost({ modules, mountElement: el });
    const term = FakeTerminal.instances[0]!;
    const search = FakeSearchAddon.instances[0]!;
    const ro = FakeResizeObserver.instances[0]!;
    const results = vi.fn();
    const unsub = host.searchControls!.onResults(results);

    document.documentElement.setAttribute("data-theme", "dark");
    document.documentElement.style.setProperty("--color-background", "#0a0a0a");
    await act(async () => {
      await Promise.resolve();
    });
    expect((term.options.theme as { background: string }).background).toBe("#0a0a0a");

    host.searchControls!.find("hello", "next");
    host.searchControls!.find("world", "previous");
    host.searchControls!.find("", "next");
    search.emit(0, 2);
    expect(search.nextCalls).toEqual(["hello"]);
    expect(search.prevCalls).toEqual(["world"]);
    expect(search.clears).toBe(1);
    expect(results).toHaveBeenCalledWith({ index: 0, count: 2 });

    // Schedule a resize frame right before teardown to verify cancellation.
    ro.fire();
    host.dispose();
    host.dispose(); // Idempotent.

    expect(ro.disconnected).toBe(1);
    expect(term.disposed).toBe(1);
    ro.fire(); // A late resize delivery cannot queue another frame.
    expect(pendingFrames.size).toBe(0);

    // Post-dispose search calls are ignored safely.
    host.searchControls!.find("after", "next");
    search.emit(1, 3);
    unsub();
    expect(search.nextCalls).toEqual(["hello"]);
    expect(results).toHaveBeenCalledTimes(1);
    expect(search.disposedSubs).toBe(0);
  });
});
