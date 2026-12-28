import { useEffect, useRef, useState } from "react";
import { ApiFailure, deleteNativeSession, importNativeSession, listNativeSessions, nativeSessionCapabilities } from "../api";
import type { EngineStatus } from "../../../api/types";
import type { AcpNativeSession } from "../../../generated/AcpNativeSession";
import type { AcpSessionCapabilities } from "../../../generated/AcpSessionCapabilities";
import { toFailure } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { NativeButton, NativeSelect } from "../../../ui/native";
import { ConfirmDialog } from "../../../ui/Dialog";
import { ErrorState } from "../../../product/ui/states";
import { SettingRow } from "../rows/SettingRow";

/** A capability read turned away as busy is asked again up to this many times, a little later each time. */
const CAPABILITY_RETRIES = 6;
const CAPABILITY_RETRY_MS = 400;

/** An ACP agent's own saved conversations, offered only when it says it can list them. */
export function NativeSessions({ engine }: { engine: EngineStatus }) {
  const projects = useWorkspace((state) => state.projects.data) ?? [];
  const toast = useUi((state) => state.pushToast);
  const [caps, setCaps] = useState<AcpSessionCapabilities | null>(null);
  const [projectId, setProjectId] = useState<string | null>(null);
  const [sessions, setSessions] = useState<AcpNativeSession[]>([]);
  const [next, setNext] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [stuck, setStuck] = useState<ApiFailure | null>(null);
  const [again, setAgain] = useState(0);
  const [deleting, setDeleting] = useState<AcpNativeSession | null>(null);
  const epoch = useRef(0);
  const operation = useRef<AbortController | null>(null);
  const active = engine.tier === "acp" && engine.installed;
  const project = projectId ?? projects[0]?.id ?? null;

  // One of this panel's requests runs at a time (`busy` gates the controls), so one owner retires it: the panel
  // going away, or a newer request replacing it. Cancelling drops the service's operation, which frees the agent.
  const begin = () => {
    operation.current?.abort();
    const abort = new AbortController();
    operation.current = abort;
    return abort;
  };
  const end = (abort: AbortController) => {
    if (operation.current === abort) operation.current = null;
  };

  useEffect(() => {
    epoch.current += 1;
    setCaps(null); setSessions([]); setNext(null); setBusy(null); setStuck(null);
    if (!active) return;
    const abort = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    let retries = 0;
    // The agent answers one thing at a time, so a second ask while the first is still being answered (the page asking
    // again, an update running) is turned away as busy. That is not "cannot list sessions": ask again shortly. Any
    // other answer (disabled, unsupported, not signed in, a start-up error) is final, and asking again would not change it.
    const ask = () =>
      nativeSessionCapabilities(engine.id, abort.signal).then(setCaps, (failure: unknown) => {
        if (abort.signal.aborted || !(failure instanceof ApiFailure) || failure.code !== "engine_busy") return;
        if (retries >= CAPABILITY_RETRIES) {
          // Still busy after the last try: say so, rather than look like an agent that cannot list sessions.
          setStuck(failure);
          return;
        }
        retries += 1;
        timer = setTimeout(ask, CAPABILITY_RETRY_MS * retries);
      });
    void ask();
    return () => {
      abort.abort();
      clearTimeout(timer);
      // A response nobody is waiting for would keep the agent's one operation, and the next ask would be refused as busy.
      operation.current?.abort();
    };
  }, [engine.id, active, again]);

  // One line for the person, whatever words the service used; the row sits with whatever else the section shows.
  const stuckRow = active && stuck ? (
    <ErrorState
      compact
      title="Couldn’t check saved sessions"
      failure={new ApiFailure(stuck.code, "The agent is busy. Try again in a moment.", stuck.status)}
      onRetry={() => setAgain((n) => n + 1)}
    />
  ) : null;
  if (!active || !caps?.can_list) return stuckRow;
  const canImport = caps.can_load || caps.can_resume;
  const fail = (title: string, failure: unknown) => toast(`${title}: ${toFailure(failure).message}`);

  const load = async (cursor?: string) => {
    if (!project || busy) return;
    const mine = epoch.current;
    // A newer list takes over from the one it replaces.
    const abort = begin();
    setBusy("list");
    try {
      const query = `?project_id=${encodeURIComponent(project)}${cursor ? `&cursor=${encodeURIComponent(cursor)}` : ""}`;
      const page = await listNativeSessions(engine.id, query, abort.signal);
      if (mine !== epoch.current || abort.signal.aborted) return;
      setSessions((current) => (cursor ? [...current, ...page.sessions] : page.sessions));
      setNext(page.next_cursor);
    } catch (failure) {
      if (!abort.signal.aborted && mine === epoch.current) fail("Could not list ACP sessions", failure);
    } finally {
      end(abort);
      if (!abort.signal.aborted && mine === epoch.current) setBusy(null);
    }
  };
  const importSession = async (session: AcpNativeSession) => {
    if (!project || busy) return;
    const mine = epoch.current;
    const abort = begin();
    setBusy(session.session_id);
    try {
      const done = await importNativeSession(engine.id, {
        project_id: project, session_id: session.session_id,
        ...(session.title ? { title: session.title } : {}), ...(session.updated_at ? { updated_at: session.updated_at } : {}),
      }, abort.signal);
      if (mine !== epoch.current || abort.signal.aborted) return;
      setSessions((current) => current.map((row) => (row.session_id === session.session_id ? { ...row, imported_thread_id: done.thread_id } : row)));
      toast(done.imported ? "ACP session imported" : "ACP session already imported");
    } catch (failure) {
      if (!abort.signal.aborted && mine === epoch.current) fail("Could not import ACP session", failure);
    } finally {
      end(abort);
      if (!abort.signal.aborted && mine === epoch.current) setBusy(null);
    }
  };
  const remove = async (session: AcpNativeSession) => {
    if (!project) return;
    const mine = epoch.current;
    const abort = begin();
    setBusy(session.session_id);
    try {
      await deleteNativeSession(engine.id, { project_id: project, session_id: session.session_id }, abort.signal);
      if (mine !== epoch.current || abort.signal.aborted) return;
      setSessions((current) => current.filter((row) => row.session_id !== session.session_id));
      toast("ACP session deleted");
    } catch (failure) {
      if (!abort.signal.aborted && mine === epoch.current) fail("Could not delete ACP session", failure);
    } finally {
      end(abort);
      if (!abort.signal.aborted && mine === epoch.current) setBusy(null);
    }
  };

  return (
    <div className="native-sessions">
      {stuckRow}
      <SettingRow title="Native sessions" description={projects.length === 0 ? "Add a project before importing sessions." : "Resume agent-owned conversations as threads."}>
        {projects.length > 0 ? (
          <>
            <NativeSelect
              ariaLabel="Project for ACP sessions"
              value={project ?? ""}
              disabled={busy !== null}
              options={projects.map((entry) => ({ value: entry.id, label: entry.name }))}
              onChange={(next) => { epoch.current += 1; setProjectId(next); setSessions([]); setNext(null); }}
            />
            <NativeButton size="sm" disabled={busy !== null || !project} onClick={() => void load()}>
              {busy === "list" ? "Loading" : sessions.length === 0 ? "List sessions" : "Refresh"}
            </NativeButton>
          </>
        ) : null}
      </SettingRow>
      {sessions.length > 0 ? (
        <ul className="native-session-list">
          {sessions.map((session) => {
            const sessionLabel = session.title ?? session.session_id;
            const importLabel = session.imported_thread_id !== null ? "Imported" : busy === session.session_id ? "Importing" : "Import";
            const deleteLabel = busy === session.session_id ? "Deleting" : "Delete";
            return (
            <li key={session.session_id}>
              <div className="native-session-text">
                <span>{sessionLabel}</span>
                <code>{session.session_id}</code>
              </div>
              <NativeButton size="sm" disabled={!canImport || session.imported_thread_id !== null || busy !== null} aria-label={`${importLabel} ${sessionLabel}`} onClick={() => void importSession(session)}>
                {importLabel}
              </NativeButton>
              {caps.can_delete ? (
                <NativeButton size="sm" variant="danger" disabled={session.imported_thread_id !== null || busy !== null} aria-label={`${deleteLabel} ${sessionLabel}`} onClick={() => setDeleting(session)}>
                  {deleteLabel}
                </NativeButton>
              ) : null}
            </li>
            );
          })}
        </ul>
      ) : null}
      {next !== null ? <NativeButton size="sm" disabled={busy !== null} onClick={() => void load(next)}>{busy === "list" ? "Loading" : "Load more"}</NativeButton> : null}
      {deleting ? (
        <ConfirmDialog title="Delete native session?" confirmLabel="Delete" tone="danger" onClose={() => setDeleting(null)} onConfirm={() => remove(deleting)}>
          <p>Permanently delete native ACP session “{deleting.title ?? deleting.session_id}”?</p>
        </ConfirmDialog>
      ) : null}
    </div>
  );
}
