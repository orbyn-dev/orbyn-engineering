import { useEffect, useRef, useState, type RefObject } from "react";
import type { Terminal as XTerm } from "@xterm/xterm";
import type { TerminalInfo } from "../../../generated/TerminalInfo";
import { isMacClient } from "../../../lib/platform";
import { toFailure } from "../../../lib/useAsync";
import { isTerminalShortcut } from "../../../product/shell/shortcuts";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import {
  detectLoopbackServerUrls,
  linkProvider,
  readingKey,
  terminalSearchMarks,
  terminalTheme,
  type TerminalSearchControls,
} from "../../panels";
import { forgetPersonKey, personKeyProtocols, type CheckoutApi } from "../api";
import {
  classifyTerminalClose,
  formatExitLabel,
  probePreUpgradeFailure,
  resolveCheckoutFilePath,
  type TerminalCloseOutcome,
} from "./codeTerminalProtocol";

export interface CodeTerminalHandle {
  clear(): void;
  focus(): void;
  fit(): void;
}

export interface CodeTerminalViewProps {
  api: CheckoutApi;
  session: TerminalInfo;
  observe: boolean;
  cwd?: string;
  readOnly?: boolean;
  onExit(id: string, exitCode: number | null): void;
  onRunAgain(): void;
  onCloseTab(): void;
  onOpenSearch(): void;
  onOpenFileLink?(path: string, line: number, column: number): void;
  onCheckCheckoutLocked?(signal?: AbortSignal): Promise<boolean>;
  onForcedObserveChange?(observing: boolean): void;
  onLoopbackUrlsChange(urls: string[]): void;
  onControlsReady(controls: TerminalSearchControls | null): void;
  handleRef: RefObject<CodeTerminalHandle | null>;
}

type BannerState =
  | null
  | { kind: "exited"; exitCode: number | null }
  | { kind: "locked" }
  | { kind: "disconnected"; message?: string };

const FALLBACK_MONO = '"JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace';

function resolvedFontFamily(codeFont: string): string {
  const custom = codeFont.trim();
  if (custom) return custom;
  if (typeof document !== "undefined") {
    const token = getComputedStyle(document.documentElement).getPropertyValue("--font-mono").trim();
    if (token) return token;
  }
  return FALLBACK_MONO;
}

const loadXterm = async () => {
  const [{ Terminal }, { FitAddon }, { SearchAddon }] = await Promise.all([
    import("@xterm/xterm"),
    import("@xterm/addon-fit"),
    import("@xterm/addon-search"),
    import("@xterm/xterm/css/xterm.css"),
  ]);
  return { Terminal, FitAddon, SearchAddon };
};

export function CodeTerminalView({
  api,
  session,
  observe,
  cwd,
  readOnly = false,
  onExit,
  onRunAgain,
  onCloseTab,
  onOpenSearch,
  onOpenFileLink,
  onCheckCheckoutLocked,
  onForcedObserveChange,
  onLoopbackUrlsChange,
  onControlsReady,
  handleRef,
}: CodeTerminalViewProps) {
  const mountRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<XTerm | null>(null);
  const fitRef = useRef<() => void>(() => undefined);
  const initialAliveRef = useRef(session.alive);
  const initialExitCodeRef = useRef(session.exit_code);
  const [attempt, setAttempt] = useState(0);
  const [forcedObserve, setForcedObserve] = useState(false);
  const [banner, setBanner] = useState<BannerState>(() =>
    session.alive ? null : { kind: "exited", exitCode: session.exit_code },
  );

  const fontSize = useUi((state) => state.typography.terminalSize);
  const fontFamily = useUi((state) => state.typography.codeFont);
  const fontSizeRef = useRef(fontSize);
  const fontFamilyRef = useRef(fontFamily);
  fontSizeRef.current = fontSize;
  fontFamilyRef.current = fontFamily;

  const callbacksRef = useRef({
    cwd,
    sessionCwd: session.cwd,
    onExit,
    onOpenSearch,
    onOpenFileLink,
    onCheckCheckoutLocked,
    onForcedObserveChange,
    onLoopbackUrlsChange,
    onControlsReady,
  });
  callbacksRef.current = {
    cwd,
    sessionCwd: session.cwd,
    onExit,
    onOpenSearch,
    onOpenFileLink,
    onCheckCheckoutLocked,
    onForcedObserveChange,
    onLoopbackUrlsChange,
    onControlsReady,
  };

  const { id } = session;
  const prevObserveRef = useRef(observe);
  useEffect(() => {
    if (prevObserveRef.current && !observe) {
      setForcedObserve(false);
    }
    prevObserveRef.current = observe;
  }, [observe]);
  useEffect(() => {
    callbacksRef.current.onForcedObserveChange?.(forcedObserve);
  }, [forcedObserve]);
  useEffect(() => () => callbacksRef.current.onForcedObserveChange?.(false), []);
  const effectiveObserve = observe || forcedObserve;

  // Apply font preference changes in place without closing or reconnecting the WebSocket.
  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    term.options.fontSize = fontSize;
    term.options.fontFamily = resolvedFontFamily(fontFamily);
    fitRef.current();
  }, [fontSize, fontFamily]);

  useEffect(() => {
    const host = mountRef.current;
    if (!host) return;
    let disposed = false;
    let release = () => {};
    let loopbackUrls: string[] = [];
    callbacksRef.current.onLoopbackUrlsChange([]);
    callbacksRef.current.onControlsReady(null);

    const publishUrls = (next: string[]) => {
      loopbackUrls = next;
      callbacksRef.current.onLoopbackUrlsChange(next);
    };

    async function connect(element: HTMLDivElement) {
      const [{ Terminal, FitAddon, SearchAddon }, protocols] = await Promise.all([
        loadXterm(),
        personKeyProtocols(),
      ]);
      if (disposed) return;

      const aliveAtStart = initialAliveRef.current;
      let live = aliveAtStart;
      let locked = false;
      let socket: WebSocket | null = null;
      const encoder = new TextEncoder();
      const decoder = new TextDecoder();
      const mac = isMacClient();

      const terminal = new Terminal({
        convertEol: false,
        fontSize: fontSizeRef.current,
        fontFamily: resolvedFontFamily(fontFamilyRef.current),
        scrollback: 5000,
        allowProposedApi: true,
        disableStdin: effectiveObserve || !aliveAtStart,
        cursorBlink:
          typeof window !== "undefined" &&
          typeof window.matchMedia === "function" &&
          !window.matchMedia("(prefers-reduced-motion: reduce)").matches,
        theme: terminalTheme(),
      });
      termRef.current = terminal;

      const fit = new FitAddon();
      terminal.loadAddon(fit);
      const search = SearchAddon ? new SearchAddon() : null;
      if (search) terminal.loadAddon(search);

      const clearTerminal = () => {
        publishUrls([]);
        terminal.clear();
      };

      const sendInput = (text: string) => {
        if (!effectiveObserve && live && !locked && socket?.readyState === WebSocket.OPEN) {
          socket.send(encoder.encode(text));
        }
      };

      if (typeof terminal.attachCustomKeyEventHandler === "function") {
        terminal.attachCustomKeyEventHandler((event) => {
          if (event.type !== "keydown") return true;
          if (isTerminalShortcut(event)) return false;
          if (readingKey(terminal, event, mac)) return false;

          const key = event.key.toLowerCase();
          const primaryMod = mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;

          // Cmd/Ctrl+F opens inline terminal scrollback search.
          if (primaryMod && !event.altKey && !event.shiftKey && key === "f") {
            event.preventDefault();
            callbacksRef.current.onOpenSearch();
            return false;
          }

          // Cmd+K (macOS) clears scrollback cleanly without sending to PTY.
          if (mac && event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && key === "k") {
            event.preventDefault();
            clearTerminal();
            return false;
          }

          // Ctrl+L clears scrollback cleanly (and lets an interactive shell redraw its prompt).
          if (event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey && key === "l") {
            clearTerminal();
            return !effectiveObserve && live && !locked;
          }

          // Copy: Cmd+C (macOS, when text selected) or Ctrl+Shift+C (all platforms).
          const macCopy = mac && event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && key === "c";
          const shiftCopy = event.ctrlKey && event.shiftKey && !event.metaKey && !event.altKey && key === "c";
          if (macCopy || shiftCopy) {
            const selected = typeof terminal.getSelection === "function" ? terminal.getSelection() : "";
            if (selected) {
              event.preventDefault();
              void navigator.clipboard?.writeText(selected).catch(() => undefined);
            }
            return false;
          }

          // Paste: Cmd+V (macOS) or Ctrl+Shift+V (all platforms), respecting read-only / locked / exited.
          const macPaste = mac && event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && key === "v";
          const shiftPaste = event.ctrlKey && event.shiftKey && !event.metaKey && !event.altKey && key === "v";
          if (macPaste || shiftPaste) {
            event.preventDefault();
            if (!effectiveObserve && live && !locked) {
              void navigator.clipboard
                ?.readText()
                .then((text) => {
                  if (!text || disposed || effectiveObserve || !live || locked) return;
                  if (typeof terminal.paste === "function") terminal.paste(text);
                  else sendInput(text);
                })
                .catch(() => undefined);
            }
            return false;
          }

          return true;
        });
      }

      const applyTheme = () => {
        if (!disposed) terminal.options.theme = terminalTheme();
      };
      const themeObserver = new MutationObserver(applyTheme);
      themeObserver.observe(document.documentElement, {
        attributes: true,
        attributeFilter: ["style", "data-theme", "data-preset"],
      });
      const themeFrame = requestAnimationFrame(applyTheme);

      terminal.open(element);

      const links =
        typeof terminal.registerLinkProvider === "function"
          ? terminal.registerLinkProvider(
              linkProvider(terminal, (link) => {
                if (link.kind === "url") {
                  window.open(link.url, "_blank", "noopener,noreferrer");
                  return;
                }
                const base = callbacksRef.current.sessionCwd ?? callbacksRef.current.cwd;
                const relative = resolveCheckoutFilePath(link.path, base);
                if (relative) {
                  callbacksRef.current.onOpenFileLink?.(relative, link.line ?? 1, link.column ?? 1);
                }
              }),
            )
          : null;

      if (search) {
        callbacksRef.current.onControlsReady({
          find: (text, direction) => {
            if (disposed) return;
            if (text === "") {
              search.clearDecorations();
              return;
            }
            const options = { decorations: terminalSearchMarks() };
            if (direction === "previous") search.findPrevious(text, options);
            else search.findNext(text, options);
          },
          onResults: (listener) => {
            if (disposed) return () => undefined;
            const sub = search.onDidChangeResults(({ resultIndex, resultCount }) => {
              if (!disposed) listener({ index: resultIndex, count: resultCount });
            });
            return () => {
              if (!disposed) sub.dispose();
            };
          },
        });
      }

      const fontsPromise = typeof document !== "undefined" ? document.fonts?.ready : undefined;
      let fontsReady = !fontsPromise;
      let sentSize = "";

      const fitAndSync = () => {
        if (disposed || !fontsReady || !element.clientWidth || !element.clientHeight) return;
        fit.fit();
        const cols = terminal.cols;
        const rows = terminal.rows;
        if (!cols || !rows) return;
        const next = JSON.stringify({ cols, rows });
        if (!effectiveObserve && live && !locked && next !== sentSize && socket?.readyState === WebSocket.OPEN) {
          socket.send(next);
          sentSize = next;
        }
      };
      fitRef.current = fitAndSync;

      handleRef.current = {
        clear: clearTerminal,
        focus: () => {
          if (!disposed) terminal.focus();
        },
        fit: fitAndSync,
      };

      let resizeFrame = 0;
      const resizeObserver = new ResizeObserver(() => {
        cancelAnimationFrame(resizeFrame);
        resizeFrame = requestAnimationFrame(() => {
          resizeFrame = 0;
          fitAndSync();
        });
      });
      resizeObserver.observe(element);

      if (fontsPromise) {
        void fontsPromise.then(() => {
          if (disposed) return;
          fontsReady = true;
          fitAndSync();
        });
      } else {
        fitAndSync();
      }

      const disposeBase = () => {
        cancelAnimationFrame(themeFrame);
        cancelAnimationFrame(resizeFrame);
        resizeObserver.disconnect();
        themeObserver.disconnect();
        links?.dispose();
        callbacksRef.current.onControlsReady(null);
        handleRef.current = null;
        fitRef.current = () => undefined;
        termRef.current = null;
        terminal.dispose();
      };
      release = disposeBase;

      if (!aliveAtStart) {
        setBanner({ kind: "exited", exitCode: initialExitCodeRef.current });
        const history = await api.scrollback(id);
        if (!disposed) terminal.write(history.text);
        return;
      }

      socket = new WebSocket(api.socketUrl(id, effectiveObserve), protocols);
      socket.binaryType = "arraybuffer";
      let opened = false;
      const probeController = new AbortController();

      const dataSub = terminal.onData((data) => {
        sendInput(data);
      });

      const applyCloseOutcome = (outcome: TerminalCloseOutcome) => {
        if (disposed) return;
        if (outcome.kind === "exited") {
          terminal.options.disableStdin = true;
          publishUrls([]);
          setBanner({ kind: "exited", exitCode: outcome.exitCode });
          callbacksRef.current.onExit(id, outcome.exitCode);
          return;
        }
        if (outcome.kind === "locked") {
          locked = true;
          terminal.options.disableStdin = true;
          setBanner({ kind: "locked" });
          return;
        }
        if (outcome.kind === "auth") {
          forgetPersonKey();
        }
        setBanner({ kind: "disconnected", message: "Disconnected" });
      };

      socket.onmessage = ({ data }: MessageEvent<string | ArrayBuffer>) => {
        if (disposed) return;
        const payload = typeof data === "string" ? data : new Uint8Array(data);
        terminal.write(payload);
        if (!effectiveObserve) {
          const textChunk = typeof payload === "string" ? payload : decoder.decode(payload, { stream: true });
          if (textChunk.includes("://")) {
            const detected = detectLoopbackServerUrls(textChunk);
            if (detected.length > 0) {
              const next = [...loopbackUrls];
              for (const url of detected) {
                const existing = next.indexOf(url);
                if (existing !== -1) next.splice(existing, 1);
                next.push(url);
              }
              publishUrls(next.slice(-8));
            }
          }
        }
      };

      socket.onopen = () => {
        if (disposed) return;
        opened = true;
        setBanner(null);
        if (fontsReady) fitAndSync();
        if (!effectiveObserve && document.activeElement === document.body) terminal.focus();
      };

      socket.onclose = (event: CloseEvent) => {
        if (disposed) return;
        live = false;
        const direct = classifyTerminalClose(event);
        if (direct.kind !== "disconnected" || opened || (event?.code ?? 1006) !== 1006) {
          applyCloseOutcome(direct);
          return;
        }
        void probePreUpgradeFailure({
          id,
          observe: effectiveObserve,
          listTerminals: (signal) => api.terminals(signal),
          isCheckoutLocked: callbacksRef.current.onCheckCheckoutLocked,
          signal: probeController.signal,
        }).then(applyCloseOutcome);
      };

      release = () => {
        probeController.abort();
        dataSub?.dispose?.();
        if (socket) {
          socket.onclose = null;
          socket.close();
        }
        disposeBase();
      };
    }

    void connect(host).catch((failure: unknown) => {
      if (!disposed) {
        setBanner({ kind: "disconnected", message: toFailure(failure).message });
      }
    });

    return () => {
      disposed = true;
      release();
    };
  }, [api, id, effectiveObserve, attempt, handleRef]);

  const reconnect = (nextObserve: boolean) => {
    setForcedObserve(nextObserve);
    setBanner(null);
    setAttempt((value) => value + 1);
  };

  return (
    <>
      {banner?.kind === "exited" ? (
        <div className="code-pty-banner" role="status">
          <span className="code-pty-banner-text">{formatExitLabel(banner.exitCode)}</span>
          {!readOnly ? (
            <span className="code-pty-banner-actions">
              <Button small onClick={onRunAgain}>Run again</Button>
              <Button small tone="quiet" onClick={onCloseTab}>Close</Button>
            </span>
          ) : null}
        </div>
      ) : banner?.kind === "locked" ? (
        <div className="code-pty-banner code-pty-banner-locked" role="status">
          <span className="code-pty-banner-text">Checkout locked — terminal is read-only</span>
          {!effectiveObserve ? (
            <span className="code-pty-banner-actions">
              <Button small tone="quiet" onClick={() => reconnect(true)}>Watch read-only</Button>
            </span>
          ) : null}
        </div>
      ) : banner?.kind === "disconnected" ? (
        <div className="code-pty-banner code-pty-banner-warn" role="status">
          <span className="code-pty-banner-text">{banner.message || "Disconnected"}</span>
          <span className="code-pty-banner-actions">
            <Button small onClick={() => reconnect(forcedObserve)}>Reconnect</Button>
          </span>
        </div>
      ) : forcedObserve && !observe ? (
        <div className="code-pty-banner code-pty-banner-locked" role="status">
          <span className="code-pty-banner-text">Observing read-only — checkout was locked</span>
          <span className="code-pty-banner-actions">
            <Button small onClick={() => reconnect(false)}>Retry writable</Button>
          </span>
        </div>
      ) : null}
      <div className="code-pty-screen">
        <div className="code-pty-mount" ref={mountRef} />
      </div>
    </>
  );
}
