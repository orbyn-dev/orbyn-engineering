import { RotateCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { isTerminalShortcut } from "../../../product/shell/shortcuts";
import { readingKey } from "./terminalKeys";
import { forgetPersonKey, personKeyProtocols } from "../api";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { charactersOver, chipId, promptWithChips, terminalSelection } from "../../../product/composer/composerContext";
import { Button } from "../../../ui/controls";
import { openThreadFileInCode } from "../files/openInEditor";
import { terminalBrowser } from "./browser/terminalBrowser";
import { detectLoopbackServerUrls } from "./browser/localhostDetector";
import { LocalhostPreviewPill } from "./browser/LocalhostPreviewPill";
import { terminalUrl } from "./terminalSocket";
import { registerTerminal, terminalKey } from "./terminalControls";
import { captureFocusReturn } from "../../../ui/focusReturn";
import { linkProvider } from "./terminalLinks";
import { ShellMarks, type Position, type ShellCommand } from "./shellMarks";
import { folderInRoot, hearShellFolder, shellFolderOf } from "./shellFolder";
import { clearReportedCommands, publishFinished } from "./shellOutcomes";
import { TerminalInput } from "./input/TerminalInput";
import type { ITheme, Terminal as XTerm } from "@xterm/xterm";

type Connection = "connecting" | "open" | "closed";

/** The text typed after a prompt, from a mark's column up to the row output began on. */
function typedText(terminal: XTerm, fromLine: number, fromCol: number, toLine: number): string {
  const buffer = terminal.buffer.active;
  let text = "";
  for (let row = fromLine; row < toLine; row += 1) {
    const line = buffer.getLine(row);
    if (!line) break;
    if (row > fromLine && !line.isWrapped) text += "\n";
    text += line.translateToString(true, row === fromLine ? fromCol : 0);
  }
  return text;
}

/** The cursor as a row that follows scrolling. */
function cursorPosition(terminal: XTerm): Position {
  const buffer = terminal.buffer.active;
  const marker = terminal.registerMarker(0);
  return { row: marker ?? { line: buffer.baseY + buffer.cursorY }, col: buffer.cursorX };
}

/** What a selection inside one marked command's output adds to its chip. */
const commandFields = (shell: ShellCommand | null): { command?: string; exitCode?: number | null } => {
  if (!shell) return {};
  const fields: { command?: string; exitCode?: number | null } = shell.command === null ? {} : { command: shell.command };
  // Still running reads as null; a command that ended unmarked carries no code at all.
  if (shell.end === null || shell.exitCode !== null) fields.exitCode = shell.exitCode;
  return fields;
};

type Selection = NonNullable<ReturnType<typeof terminalSelection>> & ReturnType<typeof commandFields>;

const cssVar = (name: string) =>
  getComputedStyle(document.documentElement).getPropertyValue(name).trim();

function parseColor(value: string): [number, number, number, number] | null {
  const trimmed = value.trim();
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(trimmed);
  if (hex) {
    const digits = hex[1]!;
    if (digits.length === 3) {
      return [
        parseInt(digits[0]! + digits[0]!, 16),
        parseInt(digits[1]! + digits[1]!, 16),
        parseInt(digits[2]! + digits[2]!, 16),
        1,
      ];
    }
    return [
      parseInt(digits.slice(0, 2), 16),
      parseInt(digits.slice(2, 4), 16),
      parseInt(digits.slice(4, 6), 16),
      1,
    ];
  }
  if (/^rgba?\(/i.test(trimmed)) {
    const parts = trimmed.match(/[\d.]+%?/g);
    if (parts && parts.length >= 3) {
      const channel = (raw: string) =>
        Math.max(0, Math.min(255, raw.endsWith("%") ? (parseFloat(raw) / 100) * 255 : parseFloat(raw)));
      const rawAlpha = parts[3];
      const alpha =
        rawAlpha === undefined
          ? 1
          : Math.max(0, Math.min(1, rawAlpha.endsWith("%") ? parseFloat(rawAlpha) / 100 : parseFloat(rawAlpha)));
      return [channel(parts[0]!), channel(parts[1]!), channel(parts[2]!), alpha];
    }
  }
  return null;
}

const ANSI_FALLBACK = {
  light: {
    black: "#27272a",
    red: "#b91c1c",
    green: "#166534",
    yellow: "#854d0e",
    blue: "#1d4ed8",
    magenta: "#a21caf",
    cyan: "#155e75",
    white: "#52525b",
    brightBlack: "#71717a",
    brightRed: "#dc2626",
    brightGreen: "#15803d",
    brightYellow: "#a16207",
    brightBlue: "#2563eb",
    brightMagenta: "#c026d3",
    brightCyan: "#0e7490",
    brightWhite: "#3f3f46",
  },
  dark: {
    black: "#3f3f46",
    red: "#f87171",
    green: "#4ade80",
    yellow: "#facc15",
    blue: "#60a5fa",
    magenta: "#e879f9",
    cyan: "#22d3ee",
    white: "#d4d4d8",
    brightBlack: "#a1a1aa",
    brightRed: "#fca5a5",
    brightGreen: "#86efac",
    brightYellow: "#fde047",
    brightBlue: "#93c5fd",
    brightMagenta: "#f0abfc",
    brightCyan: "#67e8f9",
    brightWhite: "#fafafa",
  },
} as const;

const isDarkTheme = () =>
  typeof document !== "undefined" && document.documentElement.getAttribute("data-theme") === "dark";

export const terminalTheme = (): ITheme => {
  const dark = isDarkTheme();
  const baseBg = dark ? "#0a0a0a" : "#ffffff";
  const bg = solid("--color-background", baseBg, baseBg);
  const fg = solid("--color-text", bg, dark ? "#f0f0f0" : "#111111");
  const ansi = dark ? ANSI_FALLBACK.dark : ANSI_FALLBACK.light;
  return {
    background: bg,
    foreground: fg,
    cursor: fg,
    cursorAccent: bg,
    selectionBackground: solid("--color-selected", bg),
    black: solid("--ansi-black", bg, ansi.black),
    red: solid("--ansi-red", bg, ansi.red),
    green: solid("--ansi-green", bg, ansi.green),
    yellow: solid("--ansi-yellow", bg, ansi.yellow),
    blue: solid("--ansi-blue", bg, ansi.blue),
    magenta: solid("--ansi-magenta", bg, ansi.magenta),
    cyan: solid("--ansi-cyan", bg, ansi.cyan),
    white: solid("--ansi-white", bg, ansi.white),
    brightBlack: solid("--ansi-bright-black", bg, ansi.brightBlack),
    brightRed: solid("--ansi-bright-red", bg, ansi.brightRed),
    brightGreen: solid("--ansi-bright-green", bg, ansi.brightGreen),
    brightYellow: solid("--ansi-bright-yellow", bg, ansi.brightYellow),
    brightBlue: solid("--ansi-bright-blue", bg, ansi.brightBlue),
    brightMagenta: solid("--ansi-bright-magenta", bg, ansi.brightMagenta),
    brightCyan: solid("--ansi-bright-cyan", bg, ansi.brightCyan),
    brightWhite: solid("--ansi-bright-white", bg, ansi.brightWhite),
  };
};

export function terminalSearchMarks() {
  const dark = isDarkTheme();
  const baseBg = dark ? "#0a0a0a" : "#ffffff";
  const back = solid("--color-background", baseBg, baseBg);
  const match = solid("--color-selected", back);
  const text = solid("--color-textSoft", back, dark ? "#cccccc" : "#444444");
  return {
    matchBackground: match,
    matchOverviewRuler: match,
    activeMatchBackground: match,
    activeMatchBorder: text,
    activeMatchColorOverviewRuler: text,
  };
}

/** Loaded on first use. xterm's default DOM renderer: WebGL is unsafe on WebKit. */
const loadXterm = async () => {
  const [{ Terminal }, { FitAddon }, { SearchAddon }] = await Promise.all([
    import("@xterm/xterm"),
    import("@xterm/addon-fit"),
    import("@xterm/addon-search"),
    import("@xterm/xterm/css/xterm.css"),
  ]);
  return { Terminal, FitAddon, SearchAddon };
};

/** A theme colour as the opaque #rrggbb xterm and search marks need, laid over the terminal's own background. */
function solid(name: string, backdrop: string, fallback = "#808080"): string {
  const resolve = (color: string): [number, number, number, number] | null => {
    const direct = parseColor(color);
    if (direct) return direct;
    if (typeof document === "undefined" || !document.body) return null;
    const probe = document.createElement("span");
    probe.style.color = color;
    document.body.append(probe);
    const computed = getComputedStyle(probe).color;
    probe.remove();
    return parseColor(computed);
  };
  const raw = cssVar(name);
  if (!raw) return fallback;
  const front = resolve(raw);
  const back = resolve(backdrop) ?? [255, 255, 255, 1];
  if (!front) return fallback;
  const alpha = front[3];
  const channel = (at: number) => Math.max(0, Math.min(255, Math.round(front[at]! * alpha + back[at]! * (1 - alpha))));
  return `#${[0, 1, 2].map((at) => channel(at).toString(16).padStart(2, "0")).join("")}`;
}

export function TerminalPanel({
  threadId,
  terminalId,
  observe = false,
  autoFocus = false,
  embedded = false,
  showInput = true,
  statusSlot,
}: {
  threadId: string;
  terminalId?: string;
  /** A terminal just opened takes focus once its input exists. */
  autoFocus?: boolean;
  /** Shows the output and sends nothing, so it can sit beside a running script. */
  observe?: boolean;
  /** Minimal IDE presentation: hides empty Add selection button and wraps status text. */
  embedded?: boolean;
  /** Shows the slim command input bar when connected and interactive. */
  showInput?: boolean;
  /** Optional portal target in the header bar for single-pane status controls. */
  statusSlot?: HTMLElement | null;
}) {
  const host = useRef<HTMLDivElement>(null);
  const fitHost = useRef<HTMLDivElement>(null);
  const focusOnOpen = useRef(autoFocus);
  focusOnOpen.current = autoFocus;
  const [connection, setConnection] = useState<Connection>("connecting");
  const [attempt, setAttempt] = useState(0);
  const [selection, setSelection] = useState<Selection | null>(null);
  const [loopbackUrls, setLoopbackUrls] = useState<string[]>([]);
  const theme = useUi((state) => state.theme);
  const applyThemeRef = useRef<() => void>(() => undefined);
  /** A line for a shell that has just opened, held until a socket can take it: the next one that opens, after a close. */
  const held = useRef<string[]>([]);

  useEffect(() => {
    applyThemeRef.current();
  }, [theme]);

  useEffect(() => {
    const element = host.current;
    const fitElement = fitHost.current;
    if (!element || !fitElement) return;
    let disposed = false;
    let cleanup = () => {};
    setConnection("connecting");
    setLoopbackUrls([]);

    // The key for the shell goes as a subprotocol: a socket has no headers and the key never goes in the URL.
    void Promise.all([loadXterm(), personKeyProtocols()]).then(([{ Terminal, FitAddon, SearchAddon }, protocols]) => {
      if (disposed) return;
      const terminal = new Terminal({
        convertEol: false,
        cursorBlink: false,
        fontFamily: cssVar("--font-mono"),
        fontSize: useUi.getState().typography.terminalSize,
        scrollback: 5000,
        // The search marks are decorations, which xterm still calls proposed.
        allowProposedApi: true,
        theme: terminalTheme(),
      });
      terminal.attachCustomKeyEventHandler((event) => {
        if (isTerminalShortcut(event)) return false;
        return !readingKey(terminal, event, /mac/i.test(navigator.platform));
      });
      const fit = new FitAddon();
      terminal.loadAddon(fit);
      const search = new SearchAddon();
      terminal.loadAddon(search);
      terminal.open(fitElement);
      applyThemeRef.current = () => {
        terminal.options.theme = terminalTheme();
      };
      const themeObserver = new MutationObserver(() => {
        if (!disposed) applyThemeRef.current();
      });
      themeObserver.observe(document.documentElement, {
        attributes: true,
        attributeFilter: ["style", "data-theme", "data-preset"],
      });
      const themeFrame = requestAnimationFrame(() => {
        if (!disposed) applyThemeRef.current();
      });
      // The shared focus rule puts focus on the terminal's own input, which xterm has just made.
      if (focusOnOpen.current) captureFocusReturn(element.querySelector<HTMLElement>(".xterm-helper-textarea")).restore();
      const marks = new ShellMarks((fromLine, fromCol, toLine) => typedText(terminal, fromLine, fromCol, toLine));
      // The key for everything this shell reports: its folder (OSC 7) and how each command ended (OSC 133/633).
      const key = terminalKey(threadId, terminalId);
      const oscs = [133, 633].map((ident) =>
        terminal.parser.registerOscHandler(ident, (data) => {
          marks.mark(ident, data, () => cursorPosition(terminal));
          // What the shell said a finished command ended with, for the editor's history rows.
          publishFinished(key, marks.finished());
          return true;
        }),
      );
      // The shell's own report of its folder (OSC 7) is untrusted text: parsed strictly, kept per terminal, never shown or logged.
      const folder = hearShellFolder(terminal.parser, key);
      const links = terminal.registerLinkProvider(
        linkProvider(terminal, (link) => {
          if (link.kind === "url") {
            const { linkTarget, showInBrowser } = useUi.getState();
            if (linkTarget === "in-app") showInBrowser(link.url);
            else window.open(link.url, "_blank", "noopener,noreferrer");
            return;
          }
          // Route clickable workspace file links (`path:line:col`) directly into Code mode, preserving exact position.
          let targetPath = link.path;
          const reportedFolder = shellFolderOf(key);
          const threadCwd = useWorkspace.getState().threads[threadId]?.cwd;
          if (reportedFolder && threadCwd && /^\.\.?\//.test(link.path)) {
            const sub = folderInRoot(threadCwd, reportedFolder);
            if (sub) targetPath = `${sub}${link.path.replace(/^\.\//, "")}`;
          }
          void openThreadFileInCode(threadId, targetPath, {
            line: link.line,
            endLine: link.endLine ?? null,
            column: link.column,
          });
        }),
      );

      const socket = new WebSocket(terminalUrl(threadId, window.location, terminalId, observe, !observe), protocols);
      const browser = observe ? null : terminalBrowser(threadId, terminalId, () => !disposed && socket.readyState === WebSocket.OPEN);
      socket.binaryType = "arraybuffer";
      const encoder = new TextEncoder();
      const decoder = new TextDecoder();

      let sentSize = "";
      const resize = () => {
        if (element.clientWidth === 0 || element.clientHeight === 0) return;
        fit.fit();
        const size = JSON.stringify({ cols: terminal.cols, rows: terminal.rows });
        if (socket.readyState === WebSocket.OPEN && size !== sentSize) {
          sentSize = size;
          socket.send(size);
        }
      };

      let opened = false;
      socket.onopen = () => {
        opened = true;
        setConnection("open");
        resize();
        // A Watch socket sends nothing, so it leaves the held lines for the next writable socket.
        if (!observe) for (const data of held.current.splice(0)) socket.send(encoder.encode(data));
      };
      socket.onclose = () => {
        // A browser reports a refused upgrade (403 person_required, a stale key) only as a close with no open before it, so forget
        // the cached key: the reconnect then asks the shell for a fresh one.
        if (!opened) forgetPersonKey();
        if (!disposed) setConnection("closed");
      };
      socket.onmessage = (message: MessageEvent<ArrayBuffer | string>) => {
        if (disposed) return;
        if (typeof message.data === "string" && browser?.(message.data)) return;
        const payload = typeof message.data === "string" ? message.data : new Uint8Array(message.data);
        terminal.write(payload);
        if (!observe) {
          const textChunk = typeof payload === "string" ? payload : decoder.decode(payload, { stream: true });
          if (textChunk.includes("://")) {
            const detected = detectLoopbackServerUrls(textChunk);
            if (detected.length > 0) {
              setLoopbackUrls((prev) => {
                const next = [...prev];
                for (const url of detected) {
                  const existing = next.indexOf(url);
                  if (existing !== -1) next.splice(existing, 1);
                  next.push(url);
                }
                return next.slice(-8);
              });
            }
          }
        }
      };
      const input = terminal.onData((data) => {
        if (!observe && socket.readyState === WebSocket.OPEN) socket.send(encoder.encode(data));
      });
      const chosen = terminal.onSelectionChange(() => {
        const position = terminal.getSelectionPosition();
        const picked = terminalSelection(terminal.getSelection(), position);
        const shell = picked && position
          ? marks.commandAt(Math.min(position.start.y, position.end.y), Math.max(position.start.y, position.end.y))
          : null;
        setSelection(picked ? { ...picked, ...commandFields(shell) } : null);
      });

      let frame = 0;
      const observer = new ResizeObserver(() => {
        cancelAnimationFrame(frame);
        frame = requestAnimationFrame(resize);
      });
      observer.observe(element);

      const unregister = registerTerminal(terminalKey(threadId, terminalId), {
        find: (text, direction) => {
          if (text === "") {
            search.clearDecorations();
            return;
          }
          const options = { decorations: terminalSearchMarks() };
          if (direction === "previous") search.findPrevious(text, options);
          else search.findNext(text, options);
        },
        onResults: (listener) => {
          const hear = search.onDidChangeResults(({ resultIndex, resultCount }) => listener({ index: resultIndex, count: resultCount }));
          return () => hear.dispose();
        },
        clear: () => {
          marks.clear();
          clearReportedCommands(key);
          setLoopbackUrls([]);
          terminal.clear();
        },
        fit: resize,
        write: (data) => {
          if (!observe && socket.readyState === WebSocket.OPEN) socket.send(encoder.encode(data));
        },
        writeWhenReady: (data) => {
          if (observe) return;
          if (socket.readyState === WebSocket.OPEN) socket.send(encoder.encode(data));
          else if (socket.readyState === WebSocket.CONNECTING) held.current.push(data);
        },
        interrupt: () => {
          if (!observe && socket.readyState === WebSocket.OPEN) socket.send(encoder.encode("\x03"));
        },
        output: () => {
          const buffer = terminal.buffer.active;
          const lines: string[] = [];
          for (let row = 0; row < buffer.length; row += 1) {
            const line = buffer.getLine(row);
            if (!line) continue;
            const text = line.translateToString(true);
            if (line.isWrapped && lines.length > 0) lines[lines.length - 1] += text;
            else lines.push(text);
          }
          return lines.join("\n").replace(/\s+$/, "");
        },
      });
      cleanup = () => {
        unregister();
        themeObserver.disconnect();
        cancelAnimationFrame(themeFrame);
        cancelAnimationFrame(frame);
        observer.disconnect();
        input.dispose();
        chosen.dispose();
        for (const osc of oscs) osc.dispose();
        folder.dispose();
        clearReportedCommands(key);
        links.dispose();
        socket.onclose = null;
        socket.close();
        applyThemeRef.current = () => undefined;
        marks.dispose();
        terminal.dispose();
      };
    });

    return () => {
      disposed = true;
      cleanup();
    };
  }, [threadId, terminalId, attempt, observe]);

  const statusControls = (
    <>
      <span className="term-conn-pill" data-state={connection}>
        <i className="term-conn-dot" aria-hidden="true" />
        <span className="term-conn-text">
          {connection === "open" ? "Connected" : connection === "closed" ? "Disconnected" : "Connecting"}
        </span>
      </span>
      {connection === "closed" ? (
        <Button small icon={<RotateCw size={16} aria-hidden />} onClick={() => setAttempt(attempt + 1)}>
          Reconnect
        </Button>
      ) : null}
      {observe ? null : <LocalhostPreviewPill threadId={threadId} urls={loopbackUrls} />}
      {observe ? null : (
        <Button
          small
          tone="quiet"
          className={embedded ? "term-add-selection" : undefined}
          style={embedded && !selection ? { visibility: "hidden" } : undefined}
          disabled={selection === null}
          onClick={() => {
            if (!selection) return;
            const chip = {
              id: chipId(),
              kind: "terminal" as const,
              title: "Terminal selection",
              output: selection.output,
              lineStart: selection.lineStart,
              lineEnd: selection.lineEnd,
              ...(selection.command === undefined ? {} : { command: selection.command }),
              ...(selection.exitCode === undefined ? {} : { exitCode: selection.exitCode }),
            };
            const chips = useComposerChips.getState().chips[threadId] ?? [];
            const draft = useUi.getState().drafts[threadId] ?? "";
            if (charactersOver(promptWithChips(draft, [...chips, chip])) > 0) {
              useUi
                .getState()
                .pushToast("Terminal selection exceeds the message limit. Select a smaller excerpt.");
              return;
            }
            useComposerChips.getState().add(threadId, chip);
            useUi.getState().pushToast("Selection added to your message");
          }}
        >
          Add selection
        </Button>
      )}
    </>
  );

  return (
    <div className="terminal-panel">
      {statusSlot ? createPortal(statusControls, statusSlot) : <div className="panel-bar">{statusControls}</div>}
      <div ref={host} className="terminal-host" role="group" aria-label="Terminal">
        <div ref={fitHost} className="terminal-fit" />
      </div>
      {!observe && connection === "open" && showInput ? <TerminalInput threadId={threadId} keyOf={terminalKey(threadId, terminalId)} /> : null}
    </div>
  );
}
