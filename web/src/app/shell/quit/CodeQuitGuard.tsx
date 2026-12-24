import { useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { bridge } from "../../../api/bridge";
import type { Project } from "../../../api/types";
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

function formatDrafts(changes: Request["changes"], projects: Project[] | null): string {
  return changes.map(({ session, doc }) => {
    const projectName = projects?.find(row => row.id === session.root.projectId)?.name ?? session.root.projectId;
    return `=== ${doc.file.path} (${projectName} · ${session.root.worktreeId}) ===\n${doc.text}`;
  }).join("\n\n");
}

/** Mounted independently of Chat, Code, Settings and the native host's return screen. */
export function CodeQuitGuard() {
  const [request, setRequest] = useState<Request>();
  const [installation, setInstallation] = useState<number>();
  const [reconnect, setReconnect] = useState<Request>();
  const [paused, setPaused] = useState(false);
  const [reconnectError, setReconnectError] = useState("");
  const [draftNotice, setDraftNotice] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [resuming, setResuming] = useState(false);
  const handling = useRef(false);
  const openRequestId = useRef<number | null>(null);
  const resumingRef = useRef(false);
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
      openRequestId.current = id;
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
      // Reconnect supersedes any open quit modal so it is never hidden behind a dead daemon save prompt.
      if (openRequestId.current !== null) {
        const superseded = openRequestId.current;
        openRequestId.current = null;
        handling.current = false;
        void reply("cancel", superseded).catch(() => undefined);
      }
      const changes = pendingCodeChanges();
      setRequest(undefined);
      setInstallation(undefined);
      setError("");
      setReconnectError("");
      setDraftNotice("");
      setPaused(false);
      resumingRef.current = false;
      setResuming(false);
      flushSync(() => setReconnect({ id, changes }));
      if (!changes.length) {
        resumingRef.current = true;
        setResuming(true);
        void reply("resume", id).catch(() => {
          resumingRef.current = false;
          setResuming(false);
          setReconnectError("Couldn’t reconnect. Try again after the service starts.");
        });
      }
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

  if (reconnect && !paused) {
    const resume = async (mode: "discard" | "reconnect-reapply") => {
      if (busy || resumingRef.current) return;
      resumingRef.current = true;
      setBusy(true);
      setResuming(true);
      setReconnectError("");
      setDraftNotice("");
      let undo: (() => void) | undefined;
      try {
        if (reconnect.changes.length > 0) undo = await prepareCodeExit(reconnect.changes, mode);
        await reply("resume", reconnect.id);
      } catch (reason) {
        resumingRef.current = false;
        setResuming(false);
        undo?.();
        setReconnect(current => current && ({ id: current.id, changes: pendingCodeChanges() }));
        setReconnectError(
          mode === "reconnect-reapply" && !undo && reason instanceof Error && reason.message
            ? reason.message
            : "Couldn’t reconnect. Review the remaining edits and try again.",
        );
      } finally {
        setBusy(false);
      }
    };
    const copyDrafts = async () => {
      setReconnectError("");
      setDraftNotice("");
      try {
        await navigator.clipboard.writeText(formatDrafts(reconnect.changes, projects));
        setDraftNotice("Drafts copied to clipboard.");
      } catch {
        setReconnectError("Couldn’t copy drafts. Copy the text from each file below.");
      }
    };
    const downloadDrafts = () => {
      setReconnectError("");
      setDraftNotice("");
      try {
        const blob = new Blob([formatDrafts(reconnect.changes, projects)], { type: "text/plain;charset=utf-8" });
        const url = URL.createObjectURL(blob);
        const link = document.createElement("a");
        link.href = url;
        link.download = "orbyn-unsaved-drafts.txt";
        document.body.append(link);
        link.click();
        link.remove();
        // Defer revocation so browsers finish starting the download before releasing the blob URL.
        window.setTimeout(() => URL.revokeObjectURL(url), 1000);
        setDraftNotice("Drafts downloaded.");
      } catch {
        setReconnectError("Couldn’t download drafts. Copy the text from each file below.");
      }
    };
    const edits = reconnect.changes.length > 0;
    const locked = busy || resuming;
    return <Dialog title={edits ? "Keep your edits before reconnecting" : "Reconnecting to Orbyn"} busy={locked}
      onClose={() => setPaused(true)} showClose={false} footer={<>
        <Button disabled={locked} data-dialog-focus onClick={() => setPaused(true)}>Stay here</Button>
        {edits ? <>
          <Button tone="danger" disabled={locked} onClick={() => void resume("discard")}>Discard edits and reconnect</Button>
          <Button tone="primary" busy={locked} disabled={locked} onClick={() => void resume("reconnect-reapply")}>Reconnect &amp; reapply drafts</Button>
        </> : reconnectError ? <Button tone="primary" busy={locked} disabled={locked} onClick={() => void resume("discard")}>Retry</Button> : null}
      </>}>
      {edits ? <>
        <p>The service restarted on a new connection. Reapply your unsaved drafts after reconnecting, or save a local copy first.</p>
        <div className="code-recover-actions">
          <Button small disabled={locked} onClick={() => void copyDrafts()}>Copy drafts</Button>
          <Button small disabled={locked} onClick={downloadDrafts}>Download drafts</Button>
          {draftNotice && <span className="code-recover-status" role="status">{draftNotice}</span>}
        </div>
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
  if (request) {
    const finish = async (action: "save" | "discard" | "cancel") => {
      if (busy) return;
      setBusy(true);
      setError("");
      let undo: (() => void) | undefined;
      try {
        if (action !== "cancel") undo = await prepareCodeExit(request.changes, action === "discard");
        await reply(action === "cancel" ? "cancel" : "confirm", request.id);
        openRequestId.current = null;
        setRequest(undefined);
        handling.current = false;
      } catch (reason) {
        undo?.();
        if (openRequestId.current !== request.id) return;
        if (action === "cancel") {
          openRequestId.current = null;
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
  if (installation) return (
    <Dialog title="Installing update" busy onClose={() => undefined} showClose={false}>
      <p role="status">Orbyn will restart when installation finishes.</p>
    </Dialog>
  );
  if (reconnect && paused) {
    const review = () => {
      setReconnect({ id: reconnect.id, changes: pendingCodeChanges() });
      setDraftNotice("");
      setPaused(false);
    };
    return <div className="code-reconnect" role="status">
      Service connection changed.
      <Button onClick={review}>Review and reconnect</Button>
    </div>;
  }
  return null;
}
