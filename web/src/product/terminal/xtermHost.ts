import type { FitAddon } from "@xterm/addon-fit";
import type { SearchAddon } from "@xterm/addon-search";
import type { ITerminalOptions, Terminal as XTerm } from "@xterm/xterm";
import { terminalSearchMarks, terminalTheme } from "./terminalTheme";

export interface XtermSearchControls {
  find(text: string, direction: "next" | "previous"): void;
  onResults(listener: (results: { index: number; count: number }) => void): () => void;
}

export interface XtermModules {
  Terminal: typeof import("@xterm/xterm").Terminal;
  FitAddon: typeof import("@xterm/addon-fit").FitAddon;
  SearchAddon: typeof import("@xterm/addon-search").SearchAddon;
}

/** Loaded on first use. xterm's default DOM renderer: WebGL is unsafe on WebKit. */
export async function loadXterm(): Promise<XtermModules> {
  const [{ Terminal }, { FitAddon }, { SearchAddon }] = await Promise.all([
    import("@xterm/xterm"),
    import("@xterm/addon-fit"),
    import("@xterm/addon-search"),
    import("@xterm/xterm/css/xterm.css"),
  ]);
  return { Terminal, FitAddon, SearchAddon };
}

export function createXtermSearchControls(
  search: SearchAddon,
  isDisposed: () => boolean,
): XtermSearchControls {
  return {
    find: (text, direction) => {
      if (isDisposed()) return;
      if (text === "") {
        search.clearDecorations();
        return;
      }
      const options = { decorations: terminalSearchMarks() };
      if (direction === "previous") search.findPrevious(text, options);
      else search.findNext(text, options);
    },
    onResults: (listener) => {
      if (isDisposed()) return () => undefined;
      const sub = search.onDidChangeResults(({ resultIndex, resultCount }) => {
        if (!isDisposed()) listener({ index: resultIndex, count: resultCount });
      });
      return () => {
        if (!isDisposed()) sub.dispose();
      };
    },
  };
}

export interface MountXtermHostOptions {
  modules: XtermModules;
  /** Element xterm opens into (padding-free for exact FitAddon metrics). */
  mountElement: HTMLElement;
  /** Element observed by ResizeObserver for geometry/visibility changes. Defaults to mountElement. */
  observeElement?: HTMLElement;
  /** Extra xterm constructor options (fontSize, fontFamily, cursorBlink, disableStdin, etc.). */
  terminalOptions?: Omit<ITerminalOptions, "theme">;
  /** Called immediately after a non-zero fit() completes. */
  onFit?: (cols: number, rows: number) => void;
  /** Wait for document.fonts.ready before running fit(). */
  waitForFonts?: boolean;
  /** Install custom key handler before terminal.open() if provided. */
  customKeyEventHandler?: (terminal: XTerm, event: KeyboardEvent) => boolean;
}

export interface XtermHost {
  terminal: XTerm;
  fitAddon: FitAddon;
  searchAddon: SearchAddon | null;
  searchControls: XtermSearchControls | null;
  isDisposed(): boolean;
  isFontsReady(): boolean;
  applyTheme(): void;
  fit(): void;
  dispose(): void;
}

/**
 * Shared xterm PTY host lifecycle: DOM renderer, FitAddon, SearchAddon,
 * theme/preset MutationObserver, rAF-debounced ResizeObserver guarded on
 * non-zero container dimensions, optional fonts.ready gate, and idempotent teardown.
 */
export function mountXtermHost({
  modules,
  mountElement,
  observeElement = mountElement,
  terminalOptions,
  onFit,
  waitForFonts = false,
  customKeyEventHandler,
}: MountXtermHostOptions): XtermHost {
  let disposed = false;

  const terminal = new modules.Terminal({
    convertEol: false,
    scrollback: 5000,
    // Search marks are decorations, which xterm still calls proposed.
    allowProposedApi: true,
    ...terminalOptions,
    theme: terminalTheme(),
  });

  if (customKeyEventHandler && typeof terminal.attachCustomKeyEventHandler === "function") {
    terminal.attachCustomKeyEventHandler((event) => customKeyEventHandler(terminal, event));
  }

  const fitAddon = new modules.FitAddon();
  terminal.loadAddon(fitAddon);
  const searchAddon = modules.SearchAddon ? new modules.SearchAddon() : null;
  if (searchAddon) terminal.loadAddon(searchAddon);

  const searchControls = searchAddon ? createXtermSearchControls(searchAddon, () => disposed) : null;

  const applyTheme = () => {
    if (!disposed) terminal.options.theme = terminalTheme();
  };

  const themeObserver = new MutationObserver(applyTheme);
  themeObserver.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["style", "data-theme", "data-preset"],
  });
  const themeFrame = requestAnimationFrame(applyTheme);

  terminal.open(mountElement);

  const fontsPromise = waitForFonts && typeof document !== "undefined" ? document.fonts?.ready : undefined;
  let fontsReady = !fontsPromise;

  const fit = () => {
    if (disposed || !fontsReady || observeElement.clientWidth === 0 || observeElement.clientHeight === 0) {
      return;
    }
    fitAddon.fit();
    const { cols, rows } = terminal;
    if (cols > 0 && rows > 0) onFit?.(cols, rows);
  };

  let resizeFrame = 0;
  const resizeObserver = new ResizeObserver(() => {
    cancelAnimationFrame(resizeFrame);
    resizeFrame = requestAnimationFrame(() => {
      resizeFrame = 0;
      fit();
    });
  });
  resizeObserver.observe(observeElement);

  if (waitForFonts) {
    if (fontsPromise) {
      void fontsPromise.then(() => {
        if (disposed) return;
        fontsReady = true;
        fit();
      });
    } else {
      fit();
    }
  }

  const dispose = () => {
    if (disposed) return;
    disposed = true;
    cancelAnimationFrame(themeFrame);
    cancelAnimationFrame(resizeFrame);
    resizeObserver.disconnect();
    themeObserver.disconnect();
    terminal.dispose();
  };

  return {
    terminal,
    fitAddon,
    searchAddon,
    searchControls,
    isDisposed: () => disposed,
    isFontsReady: () => fontsReady,
    applyTheme,
    fit,
    dispose,
  };
}
