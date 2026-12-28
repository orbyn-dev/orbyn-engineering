import { useLayoutEffect, useRef, useState } from "react";
import { api, importHistorySession, scanHistory } from "../api";
import type { HistoryScan } from "../../../generated/HistoryScan";
import type { HistorySession } from "../../../generated/HistorySession";
import { fullTime } from "../../../lib/format";
import { toFailure } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { settingsLabel } from "../settingsSearch";

const ENGINE_NAMES: Record<string, string> = { claude: "Claude", codex: "Codex", pi: "Pi" };

/**
 * Claude and Codex conversations from their own history folders. Scanning waits for
 * the person to ask, and an import resumes the engine's session in a trusted project.
 */
export function HistoryImport({ inSettings = false }: { inSettings?: boolean } = {}) {
  const pushToast = useUi((state) => state.pushToast);
  const [scan, setScan] = useState<HistoryScan | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  // Import belongs to the service. Only the initiating view may open its result.
  const pendingNavigation = useRef<symbol | null>(null);
  useLayoutEffect(() => () => { pendingNavigation.current = null; }, []);

  const find = async () => {
    setBusy("scan");
    try {
      setScan(await scanHistory());
    } catch (failure) {
      pushToast(`Couldn't read agent history: ${toFailure(failure).message}`);
    } finally {
      setBusy(null);
    }
  };
  const importSession = async (session: HistorySession) => {
    const request = Symbol();
    const route = window.location.hash;
    pendingNavigation.current = request;
    setBusy(`${session.engine}:${session.session_id}`);
    try {
      const done = await importHistorySession(session.engine, session.session_id);
      await useWorkspace.getState().refreshAll();
      if (pendingNavigation.current === request && window.location.hash === route) {
        navigate({ name: "thread", id: done.thread_id });
      }
    } catch (failure) {
      pushToast(`Couldn't import the session: ${toFailure(failure).message}`);
    } finally {
      setBusy(null);
    }
  };

  // A folder added by path starts untrusted; the row then offers the trust page.
  const addFolder = async (session: HistorySession) => {
    setBusy(`${session.engine}:${session.session_id}`);
    try {
      await api.addProject(session.cwd);
      await useWorkspace.getState().refreshAll();
      setScan(await scanHistory());
    } catch (failure) {
      pushToast(`Couldn't add the folder: ${toFailure(failure).message}`);
    } finally {
      setBusy(null);
    }
  };

  return (
    <SettingGroup title={inSettings ? undefined : "Agent history"}>
      <SettingRow
        title={inSettings ? settingsLabel("chat-import-history") : "Import agent history"}
        description={inSettings ? "Sessions your coding agents kept on this computer" : "Finds sessions your coding agents kept on this computer. Only each one's folder and first prompt are read."}
      >
        <Button small disabled={busy !== null} onClick={() => void find()}>
          {scan ? "Scan again" : inSettings ? "Import…" : "Find conversations"}
        </Button>
      </SettingRow>
      {scan && scan.sessions.length === 0 ? <p className="setting-line-desc" role="status">No saved conversations found.</p> : null}
      {scan?.sessions.map((session) => {
        const key = `${session.engine}:${session.session_id}`;
        return (
          <SettingRow
            key={key}
            title={session.title}
            description={`${ENGINE_NAMES[session.engine] ?? session.engine} · ${session.cwd} · ${fullTime(session.updated_at)}`}
          >
            {session.thread_id ? (
              <Button small tone="quiet" aria-label={`Open ${session.title}`} onClick={() => navigate({ name: "thread", id: session.thread_id ?? "" })}>
                Open
              </Button>
            ) : session.importable ? (
              <Button small disabled={busy !== null} aria-label={`${busy === key ? "Importing…" : "Import"} ${session.title}`} onClick={() => void importSession(session)}>
                {busy === key ? "Importing…" : "Import"}
              </Button>
            ) : session.project_id ? (
              <Button small tone="quiet" aria-label={`Trust folder for ${session.title}`} onClick={() => navigate({ name: "trust", projectId: session.project_id ?? "", threadId: null })}>
                Trust folder
              </Button>
            ) : (
              <Button small tone="quiet" disabled={busy !== null} aria-label={`${busy === key ? "Adding…" : "Add folder"} for ${session.title}`} onClick={() => void addFolder(session)}>
                {busy === key ? "Adding…" : "Add folder"}
              </Button>
            )}
          </SettingRow>
        );
      })}
      {scan?.truncated ? <p className="setting-line-desc">Only the newest conversations are listed.</p> : null}
    </SettingGroup>
  );
}
