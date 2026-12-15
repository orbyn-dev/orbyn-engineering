import { useEffect, useRef, useState } from "react";
import { bridge } from "../../../api/bridge";
import { pendingCodeChanges, prepareCodeExit } from "../../../features/ide";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Dialog } from "../../../ui/Dialog";
import { Button } from "../../../ui/controls";
import "./codeQuit.css";

type Request = { id: number; changes: ReturnType<typeof pendingCodeChanges> };
type Reply = "arm" | "show" | "confirm" | "cancel";

async function reply(action: Reply, request: number) {
  const api = bridge();
  if (!api?.invoke) throw new Error("The desktop app is unavailable.");
  await api.invoke("code_quit_guard", { action, request });
}

/** Mounted independently of Chat, Code, Settings and the native host's return screen. */
export function CodeQuitGuard() {
  const [request, setRequest] = useState<Request>();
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
    window.addEventListener("orbyn:code-quit", receive);
    void reply("arm", 0).catch(warn);
    return () => window.removeEventListener("orbyn:code-quit", receive);
  }, []);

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
