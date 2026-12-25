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
import {
  loadXterm,
  mountXtermHost,
  readCssVar,
} from "../../../product/terminal";
import type { Terminal as XTerm } from "@xterm/xterm";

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
    void Promise.all([loadXterm(), personKeyProtocols()]).then(([modules, protocols]) => {
      if (disposed) return;
      let socket: WebSocket | null = null;
      let sentSize = "";
      const xtermHost = mountXtermHost({
        modules,
        mountElement: fitElement,
        observeElement: element,
        terminalOptions: {
          cursorBlink: false,
          fontFamily: readCssVar("--font-mono"),
          fontSize: useUi.getState().typography.terminalSize,
        },
        customKeyEventHandler: (term, event) => {
          if (isTerminalShortcut(event)) return false;
          return !readingKey(term, event, /mac/i.test(navigator.platform));
        },
        onFit: (cols, rows) => {
          const size = JSON.stringify({ cols, rows });
          if (socket && socket.readyState === WebSocket.OPEN && size !== sentSize) {
            sentSize = size;
            socket.send(size);
          }
        },
      });
      const { terminal, searchControls, fit: resize } = xtermHost;
      applyThemeRef.current = xtermHost.applyTheme;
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

      socket = new WebSocket(terminalUrl(threadId, window.location, terminalId, observe, !observe), protocols);
      const ws = socket;
      const browser = observe ? null : terminalBrowser(threadId, terminalId, () => !disposed && ws.readyState === WebSocket.OPEN);
      ws.binaryType = "arraybuffer";
      const encoder = new TextEncoder();
      const decoder = new TextDecoder();

      let opened = false;
      ws.onopen = () => {
        opened = true;
        setConnection("open");
        resize();
        // A Watch socket sends nothing, so it leaves the held lines for the next writable socket.
        if (!observe) for (const data of held.current.splice(0)) ws.send(encoder.encode(data));
      };
      ws.onclose = () => {
        // A browser reports a refused upgrade (403 person_required, a stale key) only as a close with no open before it, so forget
        // the cached key: the reconnect then asks the shell for a fresh one.
        if (!opened) forgetPersonKey();
        if (!disposed) setConnection("closed");
      };
      ws.onmessage = (message: MessageEvent<ArrayBuffer | string>) => {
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
        if (!observe && ws.readyState === WebSocket.OPEN) ws.send(encoder.encode(data));
      });
      const chosen = terminal.onSelectionChange(() => {
        const position = terminal.getSelectionPosition();
        const picked = terminalSelection(terminal.getSelection(), position);
        const shell = picked && position
          ? marks.commandAt(Math.min(position.start.y, position.end.y), Math.max(position.start.y, position.end.y))
          : null;
        setSelection(picked ? { ...picked, ...commandFields(shell) } : null);
      });

      const unregister = registerTerminal(terminalKey(threadId, terminalId), {
        find: (text, direction) => searchControls?.find(text, direction),
        onResults: (listener) => searchControls?.onResults(listener) ?? (() => undefined),
        clear: () => {
          marks.clear();
          clearReportedCommands(key);
          setLoopbackUrls([]);
          terminal.clear();
        },
        fit: resize,
        write: (data) => {
          if (!observe && ws.readyState === WebSocket.OPEN) ws.send(encoder.encode(data));
        },
        writeWhenReady: (data) => {
          if (observe) return;
          if (ws.readyState === WebSocket.OPEN) ws.send(encoder.encode(data));
          else if (ws.readyState === WebSocket.CONNECTING) held.current.push(data);
        },
        interrupt: () => {
          if (!observe && ws.readyState === WebSocket.OPEN) ws.send(encoder.encode("\x03"));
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
        input.dispose();
        chosen.dispose();
        for (const osc of oscs) osc.dispose();
        folder.dispose();
        clearReportedCommands(key);
        links.dispose();
        ws.onclose = null;
        ws.close();
        applyThemeRef.current = () => undefined;
        marks.dispose();
        xtermHost.dispose();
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
