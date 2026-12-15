import { useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { bridge } from "../../../api/bridge";
import { pendingCodeChanges, prepareCodeExit } from "../../../features/ide";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Dialog } from "../../../ui/Dialog";
import { Button } from "../../../ui/controls";
import "./codeQuit.css";

type Request = { id: number; changes: ReturnType<typeof pendingCodeChanges> };
type Reply = "arm" | "show" | "confirm" | "cancel" | "install" | "block" | "resume";

async function reply(action: Reply, request: number) {
  const api = bridge();
  if (!api?.invoke) throw new Error("The desktop app is unavailable.");
  await api.invoke("code_quit_guard", { action, request });
}

/** Mounted independently of Chat, Code, Settings and the native host's return screen. */
export function CodeQuitGuard() {
  const [request, setRequest] = useState<Request>();
  const [installation, setInstallation] = useState<number>();
  const [reconnect, setReconnect] = useState<Request>();
  const [paused, setPaused] = useState(false);
  const [reconnectError, setReconnectError] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const handling = useRef(false);
  const projects = useWorkspace(state => state.projects.data);

  useEffect(() => {
    if (!bridge()?.invoke) return;
    const warn = () => useUi.getState().pushToast("Couldn’t connect to the desktop quit controls. Save edited files before quitting.");
    const receive = (event: Event) => {
      const id = (event as CustomEvent<unknown>).detail;
      if (typeof id !== "number" || !Number.isSafeInteger(id) || id < 1) return;
      if (handling.current) return;
      handling.current = true;
      const changes = pendingCodeChanges();
      if (!changes.length) {
        void reply("confirm", id).catch(warn).finally(() => { handling.current = false; });
        return;
      }
      setError("");
      setRequest({ id, changes });
      void reply("show", id).catch(warn);
    };
    const install = (id: number) => {
      // The download can finish long after the Updates page closed. Make the
      // document inert before acknowledging the install, including on Windows.
      if (handling.current || pendingCodeChanges().length) {
        void reply("block", id).catch(warn);
        return;
      }
      flushSync(() => setInstallation(id));
      void reply("install", id).catch(() => {
        setInstallation((active) => active === id ? undefined : active);
        warn();
      });
    };
    const navigate = (id: number) => {
      const changes = pendingCodeChanges();
      setReconnectError("");
      setPaused(false);
      flushSync(() => setReconnect({ id, changes }));
      if (!changes.length) void reply("resume", id).catch(() => {
        setReconnectError("Couldn’t reconnect. Try again after the service starts.");
      });
    };
    const listen = (name: string, apply: (id: number) => void) => {
      const listener = (event: Event) => {
        const id = (event as CustomEvent<unknown>).detail;
        if (typeof id === "number" && Number.isSafeInteger(id) && id > 0) apply(id);
      };
      window.addEventListener(name, listener);
      return () => window.removeEventListener(name, listener);
    };
    const unbind = [
      listen("orbyn:code-install", install),
      listen("orbyn:code-release", id => setInstallation((active) => active === id ? undefined : active)),
      listen("orbyn:code-reconnect", navigate),
    ];
    window.addEventListener("orbyn:code-quit", receive);
    void reply("arm", 0).catch(warn);
    return () => {
      window.removeEventListener("orbyn:code-quit", receive);
      unbind.forEach(stop => stop());
    };
  }, []);

  if (!request && installation) return (
    <Dialog title="Installing update" busy onClose={() => undefined} showClose={false}>
      <p role="status">Orbyn will restart when installation finishes.</p>
    </Dialog>
  );
  if (!request && reconnect) {
    const review = () => {
      setReconnect({ id: reconnect.id, changes: pendingCodeChanges() });
      setPaused(false);
    };
    const resume = async () => {
      setBusy(true);
      setReconnectError("");
      let undo: (() => void) | undefined;
      try {
        undo = await prepareCodeExit(reconnect.changes, true);
        await reply("resume", reconnect.id);
      } catch {
        undo?.();
        setReconnect(current => current && ({ id: current.id, changes: pendingCodeChanges() }));
        setReconnectError("Couldn’t reconnect. Review the remaining edits and try again.");
      } finally {
        setBusy(false);
      }
    };
    if (paused) return <div className="code-reconnect" role="status">
      Service connection changed.
      <Button onClick={review}>Review and reconnect</Button>
    </div>;
    const edits = reconnect.changes.length > 0;
    return <Dialog title={edits ? "Keep your edits before reconnecting" : "Reconnecting to Orbyn"} busy={busy}
      onClose={() => setPaused(true)} showClose={false} footer={<>
        <Button disabled={busy} data-dialog-focus onClick={() => setPaused(true)}>Stay here</Button>
        {edits || reconnectError ? <Button tone={edits ? "danger" : "primary"} busy={busy}
          onClick={() => void resume()}>{edits ? "Discard edits and reconnect" : "Retry"}</Button> : null}
      </>}>
      {edits ? <>
        <p>The service stopped. Copy your changes before reconnecting. These files are still open in this window.</p>
        {reconnect.changes.map(({ session, doc }, index) => (
          <details key={index} className="code-recover">
            <summary>{doc.file.path} · {projects?.find(row => row.id === session.root.projectId)?.name ?? session.root.projectId} · {session.root.worktreeId}</summary>
            <textarea readOnly aria-label={"Unsaved text in " + doc.file.path} spellCheck={false}
              value={doc.text} onFocus={event => event.currentTarget.select()} />
          </details>
        ))}
      </> : null}
      {reconnectError && <p role="alert" className="field-error">{reconnectError}</p>}
    </Dialog>;
  }
  if (!request) return null;
  const finish = async (action: "save" | "discard" | "cancel") => {
    if (busy) return;
    setBusy(true);
    setError("");
    let undo: (() => void) | undefined;
    try {
      if (action !== "cancel") undo = await prepareCodeExit(request.changes, action === "discard");
      await reply(action === "cancel" ? "cancel" : "confirm", request.id);
      setRequest(undefined);
      handling.current = false;
    } catch (reason) {
      undo?.();
      if (action === "cancel") {
        setRequest(undefined);
        handling.current = false;
      } else {
        setError(reason instanceof Error ? reason.message : "Couldn’t quit. Your remaining edits are still open.");
        setRequest({ id: request.id, changes: pendingCodeChanges() });
      }
    } finally {
      setBusy(false);
    }
  };
  const cancel = () => void finish("cancel");
  return <Dialog title="Save changes before quitting?" busy={busy} onClose={cancel} showClose={false} footer={<>
    <Button tone="danger" disabled={busy} onClick={() => void finish("discard")}>Discard</Button>
    <Button disabled={busy} data-dialog-focus onClick={cancel}>Cancel</Button>
    <Button tone="primary" busy={busy} disabled={busy} onClick={() => void finish("save")}>Save all</Button>
  </>}>
    <p>Quitting will close all Code workspaces. Discarding will lose the edits listed below.</p>
    <ul className="code-quit-files">
      {request.changes.map(({ session, doc }, index) => {
        const { projectId, worktreeId } = session.root;
        const name = projects?.find(project => project.id === projectId)?.name ?? projectId;
        return <li key={index}><strong>{doc.file.path}</strong> <span>{name} · {worktreeId}</span></li>;
      })}
    </ul>
    {error && <p role="alert" className="field-error">{error}</p>}
  </Dialog>;
}
