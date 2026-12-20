import { Maximize2, Minimize2, Pencil, Plus, Trash2, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { TerminalInfo } from "../../../generated/TerminalInfo";
import { toFailure } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { forgetPersonKey, personKeyProtocols, type CheckoutApi, type CodeRoot } from "../api";
import { rootKey, sessionFor, type CodeSession } from "../session/codeSession";
import "./CodeTerminal.css";

interface Props {
  root: CodeRoot;
  onClose(): void;
  readOnly?: boolean;
}

export function CodeTerminal({ root, ...props }: Props) {
  return <Sessions key={rootKey(root)} session={sessionFor(root)} {...props} />;
}

function Sessions({ session, onClose, readOnly }: Omit<Props, "root"> & { session: CodeSession }) {
  const { api, store } = session;
  const [rows, setRows] = useState<TerminalInfo[]>([]);
  const [id, select] = useState(() => store.getState().terminalId);
  const [mode, setMode] = useState<"normal" | "rename" | "stop">("normal");
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState("");
  const [expanded, expand] = useState(false);
  const [reload, refresh] = useState(0);
  const current = rows.find((item) => item.id === id) ?? rows[0];

  // Remember only a selection confirmed by this checkout's list. A late response
  // after unmount must not change a newer selection in the same checkout.
  const activeId = current?.id;
  useEffect(() => {
    if (!activeId && (busy || error)) return;
    if (store.getState().terminalId !== activeId) store.setState({ terminalId: activeId });
  }, [store, activeId, busy, error]);

  useEffect(() => {
    const controller = new AbortController();
    api.terminals(controller.signal).then((list) => {
      if (!controller.signal.aborted) {
        setRows(list);
        setError("");
      }
    }, (failure: unknown) => {
      if (!controller.signal.aborted) setError(toFailure(failure).message);
    }).finally(() => {
      if (!controller.signal.aborted) setBusy(false);
    });
    return () => controller.abort();
  }, [api, reload]);

  async function change(action: () => Promise<void>) {
    if (busy || readOnly) return;
    setBusy(true);
    setError("");
    try {
      await action();
      setMode("normal");
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusy(false);
    }
  }
  const create = () => void change(async () => {
    const session = await api.openTerminal({});
    setRows((list) => [...list, session]);
    select(session.id);
  });
  return <section className="code-pty" aria-label="Terminal" data-expanded={expanded || undefined}>
    <div className="code-pty-tools">
      <strong>Terminal</strong>
      {current && mode === "rename" ? (
        <form onSubmit={(event) => {
          event.preventDefault();
          const title = String(new FormData(event.currentTarget).get("title") ?? "").trim();
          if (title) void change(async () => {
            const next = await api.renameTerminal(current.id, { title });
            setRows((list) => list.map((item) => item.id === current.id ? next : item));
          });
        }}>
          <input autoFocus name="title" aria-label="Terminal name" defaultValue={current.title} required maxLength={80}
            onKeyDown={(event) => { if (event.key === "Escape") setMode("normal"); }} />
          <button disabled={busy}>Save</button>
          <button type="button" onClick={() => setMode("normal")}>Cancel</button>
        </form>
      ) : current && mode === "stop" ? (
        <>
          <span>End {current.title}?</span>
          <button disabled={busy} onClick={() => void change(async () => {
            await api.closeTerminal(current.id);
            setRows((list) => list.filter((item) => item.id !== current.id));
          })}>End session</button>
          <button onClick={() => setMode("normal")}>Cancel</button>
        </>
      ) : (
        <>
          {current && <select aria-label="Active terminal" value={current.id} onChange={(event) => select(event.target.value)}>
            {rows.map((item) => <option key={item.id} value={item.id}>{item.title}{item.alive ? "" : " · Exited"}</option>)}
          </select>}
          {readOnly ? <span>Read only</span> : <>
            <button aria-label="New terminal" title="New terminal" disabled={busy} onClick={create}><Plus /></button>
            {current && <>
              <button aria-label="Rename terminal" title="Rename terminal" disabled={busy} onClick={() => setMode("rename")}><Pencil /></button>
              <button aria-label="End terminal" title="End terminal" disabled={busy} onClick={() => setMode("stop")}><Trash2 /></button>
            </>}
          </>}
        </>
      )}
      <button aria-label={expanded ? "Restore terminal" : "Maximize terminal"} onClick={() => expand(!expanded)}>
        {expanded ? <Minimize2 /> : <Maximize2 />}
      </button>
      <button aria-label="Hide terminal" title="Hide terminal" onClick={onClose}><X /></button>
    </div>
    {error && <div role="alert">{error} <button disabled={busy} onClick={() => {
      setBusy(true);
      setMode("normal");
      refresh((value) => value + 1);
    }}>Refresh sessions</button></div>}
    {current ? <ConsoleView key={current.id} api={api} session={current} observe={Boolean(readOnly)} /> :
      !error && <div className="code-pty-empty">{busy ? "Loading terminals…" : readOnly ? "No terminals to observe" :
        <button onClick={create}>Start terminal</button>}</div>}
  </section>;
}

function ConsoleView({ api, session, observe }: { api: CheckoutApi; session: TerminalInfo; observe: boolean }) {
  const mount = useRef<HTMLDivElement>(null);
  const [attempt, retry] = useState(0);
  const [status, report] = useState("");
  const fontSize = useUi((state) => state.typography.terminalSize);
  const fontFamily = useUi((state) => state.typography.codeFont);
  const { id, alive } = session;
  useEffect(() => {
    const host = mount.current;
    if (!host) return;
    let disposed = false;
    let release = () => {};
    async function connect(element: HTMLDivElement) {
      const [{ Terminal }, { FitAddon }, protocols] = await Promise.all([
        import("@xterm/xterm"), import("@xterm/addon-fit"), personKeyProtocols(), import("@xterm/xterm/css/xterm.css"),
      ]);
      if (disposed) return;
      const palette = () => {
        const style = getComputedStyle(element);
        return { background: style.backgroundColor, foreground: style.color, cursor: style.color };
      };
      const terminal = new Terminal({
        fontSize, fontFamily: fontFamily || '"JetBrains Mono", monospace', disableStdin: observe || !alive,
        cursorBlink: !window.matchMedia("(prefers-reduced-motion: reduce)").matches,
        theme: palette(),
      });
      const themes = new MutationObserver(() => { terminal.options.theme = palette(); });
      themes.observe(document.documentElement, { attributes: true, attributeFilter: ["style", "data-theme", "data-preset"] });
      const dispose = () => {
        themes.disconnect();
        terminal.dispose();
      };
      release = dispose;
      const fit = new FitAddon();
      terminal.loadAddon(fit);
      terminal.open(element);
      fit.fit();
      if (!alive) {
        const history = await api.scrollback(id);
        if (!disposed) terminal.write(history.text);
        return;
      }
      const socket = new WebSocket(api.socketUrl(id, observe), protocols);
      socket.binaryType = "arraybuffer";
      let opened = false;
      let size = "";
      const resize = () => {
        if (disposed || !element.clientWidth || !element.clientHeight) return;
        fit.fit();
        const next = JSON.stringify({ cols: terminal.cols, rows: terminal.rows });
        if (!observe && next !== size && socket.readyState === WebSocket.OPEN) {
          socket.send(next);
          size = next;
        }
      };
      const observer = new ResizeObserver(resize);
      observer.observe(element);
      const encoder = new TextEncoder();
      terminal.onData((data) => {
        if (!observe && socket.readyState === WebSocket.OPEN) socket.send(encoder.encode(data));
      });
      socket.onmessage = ({ data }: MessageEvent<string | ArrayBuffer>) => {
        if (!disposed) terminal.write(typeof data === "string" ? data : new Uint8Array(data));
      };
      socket.onopen = () => {
        if (disposed) return;
        opened = true;
        report("");
        resize();
        if (!observe && document.activeElement === document.body) terminal.focus();
      };
      socket.onclose = () => {
        if (disposed) return;
        if (!opened) forgetPersonKey();
        report("Terminal disconnected");
      };
      release = () => {
        observer.disconnect();
        socket.close();
        dispose();
      };
    }
    void connect(host).catch((failure: unknown) => { if (!disposed) report(toFailure(failure).message); });
    return () => { disposed = true; release(); };
  }, [api, id, alive, observe, attempt, fontSize, fontFamily]);
  return <>
    {status && <div role="status">{status} <button onClick={() => { report(""); retry(attempt + 1); }}>Reconnect</button></div>}
    <div className="code-pty-screen" ref={mount} />
  </>;
}
