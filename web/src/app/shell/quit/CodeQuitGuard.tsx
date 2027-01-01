import { useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { bridge } from "../../../api/bridge";
import type { Project } from "../../../api/types";
import {
  copyDraftText,
  discardOrphanedDrafts,
  downloadDraftText,
  formatOrphanedDraftsText,
  orphanedDrafts,
  pendingCodeChanges,
  prepareCodeExit,
  resolveOrphanedProjectName,
  restoreOrphanedDrafts,
  uniqueExternalDirtyBuffers,
  type ExternalDirtyBuffer,
  type OrphanedDraft,
} from "../../../features/ide";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Dialog } from "../../../ui/Dialog";
import { Button } from "../../../ui/controls";
import "./codeQuit.css";

type Request = {
  id: number;
  changes: ReturnType<typeof pendingCodeChanges>;
  external: ExternalDirtyBuffer[];
  orphaned: OrphanedDraft[];
};
type Reply = "arm" | "show" | "confirm" | "cancel" | "install" | "block" | "resume";

function collectPending() {
  const changes = pendingCodeChanges();
  return { changes, external: uniqueExternalDirtyBuffers(changes), orphaned: orphanedDrafts() };
}
const hasPending = (p: Omit<Request, "id">) => p.changes.length > 0 || p.external.length > 0 || p.orphaned.length > 0;

function prepareOrphanedExit(orphaned: OrphanedDraft[], discard: boolean, verb: string): (() => void) | undefined {
  const live = orphanedDrafts();
  if (orphaned.length === 0 && live.length === 0) return undefined;
  if (live.length !== orphaned.length || live.some((d, i) => orphaned[i]?.id !== d.id || orphaned[i]?.text !== d.text)) {
    throw new Error("The edited files changed. Review the list and try again.");
  }
  if (!discard) throw new Error(`Recovered edits from a removed project or checkout are read-only and cannot be saved. Copy, download, or discard them before ${verb}.`);
  discardOrphanedDrafts(orphaned.map(d => d.id));
  return () => restoreOrphanedDrafts(orphaned);
}

async function prepareExternalExit(external: ExternalDirtyBuffer[], discard: boolean): Promise<(() => void) | undefined> {
  if (external.length === 0) return undefined;
  const live = uniqueExternalDirtyBuffers(pendingCodeChanges());
  if (live.some((buffer) => buffer.saving)) {
    throw new Error("A file is being saved. Wait for it to finish, then try again.");
  }
  if (live.length !== external.length || live.some((buffer, index) => external[index]?.id !== buffer.id || external[index]?.text !== buffer.text)) {
    throw new Error("The edited files changed. Review the list and try again.");
  }
  if (discard) {
    const snapshots = live.map((buffer) => ({
      buffer,
      snapshot: { text: buffer.text, saved: buffer.saved, revision: buffer.revision },
    }));
    for (const { buffer } of snapshots) buffer.discard();
    return () => {
      for (const { buffer, snapshot } of snapshots) buffer.restore(snapshot);
    };
  }
  for (const buffer of live) {
    if (!await buffer.save()) {
      throw new Error(`Couldn’t save ${buffer.path}. Review it in the file tab and try again.`);
    }
  }
  return undefined;
}

async function reply(action: Reply, request: number) {
  const api = bridge();
  if (!api?.invoke) throw new Error("The desktop app is unavailable.");
  await api.invoke("code_quit_guard", { action, request });
}

async function resolveReload(id: number, approve: boolean) {
  const api = bridge();
  if (!api?.invoke) throw new Error("The desktop app is unavailable.");
  await api.invoke("resolve_code_reload", { id, approve });
}

function formatDrafts(changes: Request["changes"], external: ExternalDirtyBuffer[], orphaned: OrphanedDraft[], projects: Project[] | null): string {
  const codeParts = changes.map(({ session, doc }) =>
    `=== ${doc.file.path} (${resolveOrphanedProjectName(session.root.projectId, projects)} · ${session.root.worktreeId}) ===\n${doc.text}`);
  const externalParts = external.map((buffer) =>
    `=== ${buffer.path} (${resolveOrphanedProjectName(buffer.projectId, projects)} · ${buffer.worktreeId || buffer.worktreePath || "file panel"}) ===\n${buffer.text}`);
  const orphanedText = formatOrphanedDraftsText(orphaned, projects);
  return [...codeParts, ...externalParts, ...(orphanedText ? [orphanedText] : [])].join("\n\n");
}

function ExitFilesBody({ req, projects, busy, notice, setNotice, setErr }: {
  req: Request; projects: Project[] | null; busy: boolean; notice: string;
  setNotice(msg: string): void; setErr(msg: string): void;
}) {
  const exportText = () => formatDrafts(req.changes, req.external, req.orphaned, projects);
  const onCopy = () => void copyDraftText(exportText()).then(ok => { setErr(ok ? "" : "Couldn’t copy drafts."); setNotice(ok ? "Drafts copied to clipboard." : ""); });
  const onDownload = () => { const ok = downloadDraftText(exportText(), "orbyn-unsaved-drafts.txt"); setErr(ok ? "" : "Couldn’t download drafts."); setNotice(ok ? "Drafts downloaded." : ""); };
  return <>
    {req.orphaned.length > 0 && (
      <div className="code-recover-actions">
        <Button small disabled={busy} onClick={onCopy}>Copy drafts</Button>
        <Button small disabled={busy} onClick={onDownload}>Download drafts</Button>
        {notice && <span className="code-recover-status" role="status">{notice}</span>}
      </div>
    )}
    <ul className="code-quit-files">
      {req.changes.map(({ session, doc }, index) => (
        <li key={`code-${index}`}><strong>{doc.file.path}</strong> <span>{resolveOrphanedProjectName(session.root.projectId, projects)} · {session.root.worktreeId}</span></li>
      ))}
      {req.external.map((buffer) => (
        <li key={`ext-${buffer.id}`}><strong>{buffer.path}</strong> <span>{resolveOrphanedProjectName(buffer.projectId, projects)} · {buffer.worktreeId || "File panel"}</span></li>
      ))}
      {req.orphaned.map((draft) => (
        <li key={`orphaned-${draft.id}`}>
          <strong>{draft.path}</strong> <span>{resolveOrphanedProjectName(draft.root.projectId, projects)} · {draft.root.worktreeId} · rev {draft.root.revision.slice(0, 8)} · Read-only — export or discard</span>
          <details className="code-recover">
            <summary>Preview {draft.path}</summary>
            <textarea readOnly aria-label={"Recovered unsaved text in " + draft.path} spellCheck={false} value={draft.text} onFocus={e => e.currentTarget.select()} />
          </details>
        </li>
      ))}
    </ul>
  </>;
}

/** Mounted independently of Chat, Code, Settings and the native host's return screen. */
export function CodeQuitGuard() {
  const [request, setRequest] = useState<Request>();
  const [reloadRequest, setReloadRequest] = useState<Request>();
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
  const reloadHandling = useRef(false);
  const openReloadId = useRef<number | null>(null);
  const inFlightReloadId = useRef<number | null>(null);
  const installationRef = useRef<number | undefined>(undefined);
  const reconnectRef = useRef(false);
  const resumingRef = useRef(false);
  const projects = useWorkspace(state => state.projects.data);

  useEffect(() => {
    if (!bridge()?.invoke) return;
    const warn = () => useUi.getState().pushToast("Couldn’t connect to the desktop quit controls. Save edited files before quitting.");
    const updateInstallation = (next: number | undefined | ((active: number | undefined) => number | undefined)) => {
      if (typeof next === "function") {
        setInstallation((active) => {
          const resolved = next(active);
          installationRef.current = resolved;
          return resolved;
        });
      } else {
        installationRef.current = next;
        setInstallation(next);
      }
    };
    const dismissOpenReload = () => {
      if (openReloadId.current === null) return;
      const superseded = openReloadId.current;
      openReloadId.current = null;
      reloadHandling.current = false;
      setReloadRequest(undefined);
      void resolveReload(superseded, false).catch(() => undefined);
    };
    const receive = (event: Event) => {
      const id = (event as CustomEvent<unknown>).detail;
      if (typeof id !== "number" || !Number.isSafeInteger(id) || id < 1) return;
      if (handling.current) return;
      dismissOpenReload();
      handling.current = true;
      const pending = collectPending();
      if (!hasPending(pending)) {
        void reply("confirm", id).catch(warn).finally(() => { handling.current = false; });
        return;
      }
      openRequestId.current = id;
      setError("");
      setDraftNotice("");
      setRequest({ id, ...pending });
      void reply("show", id).catch(warn);
    };
    const receiveReload = (event: Event) => {
      const detail = (event as CustomEvent<unknown>).detail as { id?: unknown; force?: unknown } | null | undefined;
      const id = detail?.id;
      if (typeof id !== "number" || !Number.isSafeInteger(id) || id < 1 || typeof detail?.force !== "boolean") return;
      if (openReloadId.current === id) return;
      if (reloadHandling.current && openReloadId.current === null && inFlightReloadId.current === id) {
        return;
      }
      if (handling.current || reloadHandling.current || installationRef.current !== undefined || reconnectRef.current) {
        void resolveReload(id, false).catch(() => undefined);
        return;
      }
      reloadHandling.current = true;
      const pending = collectPending();
      if (!hasPending(pending)) {
        inFlightReloadId.current = id;
        void resolveReload(id, true)
          .catch(warn)
          .finally(() => {
            if (inFlightReloadId.current === id) inFlightReloadId.current = null;
            reloadHandling.current = false;
          });
        return;
      }
      openReloadId.current = id;
      setError("");
      setDraftNotice("");
      setReloadRequest({ id, ...pending });
    };
    const install = (id: number) => {
      // The download can finish long after the Updates page closed. Make the
      // document inert before acknowledging the install, including on Windows.
      const pending = collectPending();
      if (handling.current || reloadHandling.current || hasPending(pending)) {
        void reply("block", id).catch(warn);
        return;
      }
      flushSync(() => updateInstallation(id));
      void reply("install", id).catch(() => {
        updateInstallation((active) => active === id ? undefined : active);
        warn();
      });
    };
    const navigate = (id: number) => {
      // Reconnect supersedes any open quit or reload modal so it is never hidden behind a dead daemon save prompt.
      if (openRequestId.current !== null) {
        const superseded = openRequestId.current;
        openRequestId.current = null;
        handling.current = false;
        void reply("cancel", superseded).catch(() => undefined);
      }
      dismissOpenReload();
      reconnectRef.current = true;
      const pending = collectPending();
      setRequest(undefined);
      updateInstallation(undefined);
      setError("");
      setReconnectError("");
      setDraftNotice("");
      setPaused(false);
      resumingRef.current = false;
      setResuming(false);
      flushSync(() => setReconnect({ id, ...pending }));
      if (!hasPending(pending)) {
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
      listen("orbyn:code-release", id => updateInstallation((active) => active === id ? undefined : active)),
      listen("orbyn:code-reconnect", navigate),
    ];
    window.addEventListener("orbyn:code-quit", receive);
    window.addEventListener("orbyn:code-reload", receiveReload);
    void reply("arm", 0).catch(warn);
    return () => {
      window.removeEventListener("orbyn:code-quit", receive);
      window.removeEventListener("orbyn:code-reload", receiveReload);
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
      let undoCode: (() => void) | undefined;
      let undoExternal: (() => void) | undefined;
      let undoOrphaned: (() => void) | undefined;
      let staged = false;
      try {
        if (reconnect.changes.length > 0) undoCode = await prepareCodeExit(reconnect.changes, mode);
        if (reconnect.external.length > 0 && mode === "discard") {
          undoExternal = await prepareExternalExit(reconnect.external, true);
        }
        undoOrphaned = prepareOrphanedExit(reconnect.orphaned, mode === "discard", "reconnecting");
        staged = true;
        await reply("resume", reconnect.id);
      } catch (reason) {
        resumingRef.current = false;
        setResuming(false);
        undoOrphaned?.();
        undoExternal?.();
        undoCode?.();
        setReconnect(current => current && ({ id: current.id, ...collectPending() }));
        setReconnectError(
          (!staged || (mode === "reconnect-reapply" && !undoCode)) && reason instanceof Error && reason.message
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
        await navigator.clipboard.writeText(formatDrafts(reconnect.changes, reconnect.external, reconnect.orphaned, projects));
        setDraftNotice("Drafts copied to clipboard.");
      } catch {
        setReconnectError("Couldn’t copy drafts. Copy the text from each file below.");
      }
    };
    const downloadDrafts = () => {
      setReconnectError("");
      setDraftNotice("");
      try {
        const blob = new Blob([formatDrafts(reconnect.changes, reconnect.external, reconnect.orphaned, projects)], { type: "text/plain;charset=utf-8" });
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
    const edits = hasPending(reconnect);
    const locked = busy || resuming;
    return <Dialog title={edits ? "Keep your edits before reconnecting" : "Reconnecting to Orbyn"} busy={locked}
      onClose={() => setPaused(true)} showClose={false} footer={<>
        <Button disabled={locked} data-dialog-focus onClick={() => setPaused(true)}>Stay here</Button>
        {edits ? <>
          <Button tone="danger" disabled={locked} onClick={() => void resume("discard")}>Discard edits and reconnect</Button>
          {reconnect.changes.length > 0 && reconnect.orphaned.length === 0 ? (
            <Button tone="primary" busy={locked} disabled={locked} onClick={() => void resume("reconnect-reapply")}>Reconnect &amp; reapply drafts</Button>
          ) : null}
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
          <details key={`code-${index}`} className="code-recover">
            <summary>{doc.file.path} · {projects?.find(row => row.id === session.root.projectId)?.name ?? session.root.projectId} · {session.root.worktreeId}</summary>
            <textarea readOnly aria-label={"Unsaved text in " + doc.file.path} spellCheck={false}
              value={doc.text} onFocus={event => event.currentTarget.select()} />
          </details>
        ))}
        {reconnect.external.map((buffer) => (
          <details key={`ext-${buffer.id}`} className="code-recover">
            <summary>{buffer.path} · {projects?.find(row => row.id === buffer.projectId)?.name ?? buffer.projectId} · {buffer.worktreeId || "File panel"}</summary>
            <textarea readOnly aria-label={"Unsaved text in " + buffer.path} spellCheck={false}
              value={buffer.text} onFocus={event => event.currentTarget.select()} />
          </details>
        ))}
        {reconnect.orphaned.map((draft) => (
          <details key={`orphaned-${draft.id}`} className="code-recover">
            <summary>{draft.path} · {resolveOrphanedProjectName(draft.root.projectId, projects)} · {draft.root.worktreeId} · rev {draft.root.revision.slice(0, 8)} · Read-only — export or discard</summary>
            <textarea readOnly aria-label={"Recovered unsaved text in " + draft.path} spellCheck={false}
              value={draft.text} onFocus={event => event.currentTarget.select()} />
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
      setError(""); setDraftNotice("");
      let undoCode: (() => void) | undefined;
      let undoExternal: (() => void) | undefined;
      let undoOrphaned: (() => void) | undefined;
      try {
        if (action !== "cancel") {
          const discard = action === "discard";
          if (request.changes.length > 0) undoCode = await prepareCodeExit(request.changes, discard);
          if (request.external.length > 0) undoExternal = await prepareExternalExit(request.external, discard);
          undoOrphaned = prepareOrphanedExit(request.orphaned, discard, "quitting");
        }
        if (openRequestId.current !== request.id) {
          undoOrphaned?.();
          undoExternal?.();
          undoCode?.();
          return;
        }
        await reply(action === "cancel" ? "cancel" : "confirm", request.id);
        if (openRequestId.current === request.id) {
          openRequestId.current = null;
          setRequest(undefined);
          handling.current = false;
        }
      } catch (reason) {
        undoOrphaned?.();
        undoExternal?.();
        undoCode?.();
        if (openRequestId.current !== request.id) return;
        if (action === "cancel") {
          openRequestId.current = null;
          setRequest(undefined);
          handling.current = false;
        } else {
          setError(reason instanceof Error ? reason.message : "Couldn’t quit. Your remaining edits are still open.");
          setRequest({ id: request.id, ...collectPending() });
        }
      } finally {
        setBusy(false);
      }
    };
    const cancel = () => void finish("cancel");
    const hasWritable = request.changes.length > 0 || request.external.length > 0;
    return <Dialog title="Save changes before quitting?" busy={busy} onClose={cancel} showClose={false} footer={<>
      <Button tone="danger" disabled={busy} onClick={() => void finish("discard")}>Discard</Button>
      <Button disabled={busy} data-dialog-focus onClick={cancel}>Cancel</Button>
      {hasWritable && <Button tone="primary" busy={busy} disabled={busy} onClick={() => void finish("save")}>Save all</Button>}
    </>}>
      <p>Quitting will close all Code workspaces. Discarding will lose the edits listed below.</p>
      <ExitFilesBody req={request} projects={projects} busy={busy} notice={draftNotice} setNotice={setDraftNotice} setErr={setError} />
      {error && <p role="alert" className="field-error">{error}</p>}
    </Dialog>;
  }
  if (reloadRequest) {
    const finishReload = async (action: "save" | "discard" | "cancel") => {
      if (busy) return;
      setBusy(true);
      setError(""); setDraftNotice("");
      let undoCode: (() => void) | undefined;
      let undoExternal: (() => void) | undefined;
      let undoOrphaned: (() => void) | undefined;
      try {
        if (action !== "cancel") {
          const discard = action === "discard";
          if (reloadRequest.changes.length > 0) undoCode = await prepareCodeExit(reloadRequest.changes, discard);
          if (reloadRequest.external.length > 0) undoExternal = await prepareExternalExit(reloadRequest.external, discard);
          undoOrphaned = prepareOrphanedExit(reloadRequest.orphaned, discard, "reloading");
        }
        if (openReloadId.current !== reloadRequest.id) {
          undoOrphaned?.();
          undoExternal?.();
          undoCode?.();
          return;
        }
        await resolveReload(reloadRequest.id, action !== "cancel");
        if (openReloadId.current === reloadRequest.id) {
          openReloadId.current = null;
          setReloadRequest(undefined);
          reloadHandling.current = false;
        }
      } catch (reason) {
        undoOrphaned?.();
        undoExternal?.();
        undoCode?.();
        if (openReloadId.current !== reloadRequest.id) return;
        if (action === "cancel") {
          openReloadId.current = null;
          setReloadRequest(undefined);
          reloadHandling.current = false;
        } else {
          setError(reason instanceof Error ? reason.message : "Couldn’t reload. Your remaining edits are still open.");
          setReloadRequest({ id: reloadRequest.id, ...collectPending() });
        }
      } finally {
        setBusy(false);
      }
    };
    const cancelReload = () => void finishReload("cancel");
    const hasWritable = reloadRequest.changes.length > 0 || reloadRequest.external.length > 0;
    return <Dialog title="Save changes before reloading?" busy={busy} onClose={cancelReload} showClose={false} footer={<>
      <Button tone="danger" disabled={busy} onClick={() => void finishReload("discard")}>Discard &amp; Reload</Button>
      <Button disabled={busy} data-dialog-focus onClick={cancelReload}>Cancel</Button>
      {hasWritable && <Button tone="primary" busy={busy} disabled={busy} onClick={() => void finishReload("save")}>Save &amp; Reload</Button>}
    </>}>
      <p>Reloading will discard unsaved Code edits. Save your changes first or discard them to continue.</p>
      <ExitFilesBody req={reloadRequest} projects={projects} busy={busy} notice={draftNotice} setNotice={setDraftNotice} setErr={setError} />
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
      setReconnect({ id: reconnect.id, ...collectPending() });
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
