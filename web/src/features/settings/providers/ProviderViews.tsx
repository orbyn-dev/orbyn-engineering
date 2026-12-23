import { ChevronLeft } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api, importHistorySession, scanHistory } from "../api";
import type { HistoryScan } from "../../../generated/HistoryScan";
import type { HistorySession } from "../../../generated/HistorySession";
import { toFailure } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { NativeButton } from "../../../ui/native";
import { Empty, Loading } from "../../../product/ui/states";
import { folderName, historyKey, SessionPickTable } from "../../../product/ui/SessionPickTable";


export function BackBar({
  title,
  onBack,
  backLabel = "Providers",
  children,
}: {
  title: string;
  onBack(): void;
  backLabel?: string;
  children?: React.ReactNode;
}) {
  return (
    <div className="set-back">
      <NativeButton size="sm" variant="ghost" icon={<ChevronLeft size={13} strokeWidth={1.5} aria-hidden />} onClick={onBack}>{backLabel}</NativeButton>
      <h2 className="set-back-title" tabIndex={-1}>{title}</h2>
      {children ? <span className="set-back-end">{children}</span> : null}
    </div>
  );
}

/** Sessions the coding agents kept outside Orbyn, picked and imported as threads. */
export function HistoryImportView({ onBack }: { onBack(): void }) {
  const pushToast = useUi((state) => state.pushToast);
  const [scan, setScan] = useState<HistoryScan | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState<string | null>(null);
  const find = async () => {
    setBusy("scan");
    try {
      const next = await scanHistory();
      setScan(next);
      setPicked(new Set(next.sessions.filter((session) => session.importable && !session.thread_id).map(historyKey)));
    } catch (failure) {
      pushToast(`Couldn't read agent history: ${toFailure(failure).message}`);
    } finally { setBusy(null); }
  };
  const scanned = useRef(false);
  useEffect(() => {
    if (scanned.current) return;
    scanned.current = true;
    void find();
  });
  const available = (scan?.sessions ?? []).filter((session) => session.importable && !session.thread_id);
  const importPicked = async () => {
    setBusy("import");
    let last: string | null = null, done = 0;
    for (const session of available.filter((entry) => picked.has(historyKey(entry)))) {
      try {
        const result = await importHistorySession(session.engine, session.session_id);
        last = result.thread_id; done += 1;
      } catch (failure) { pushToast(`Couldn't import ${session.title}: ${toFailure(failure).message}`); }
    }
    await useWorkspace.getState().refreshAll();
    setBusy(null);
    if (done === 1 && last) navigate({ name: "thread", id: last });
    else if (done > 0) { pushToast(`Imported ${done} sessions`); await find(); }
  };
  const addFolder = async (session: HistorySession) => {
    setBusy(historyKey(session));
    try { await api.addProject(session.cwd); await useWorkspace.getState().refreshAll(); await find(); }
    catch (failure) { pushToast(`Couldn't add the folder: ${toFailure(failure).message}`); }
    finally { setBusy(null); }
  };
  const projects = new Set((scan?.sessions ?? []).map((session) => session.cwd)).size;
  return (
    <>
      <BackBar title="Agent history import" onBack={onBack} />
      {scan === null ? (busy === "scan" ? <Loading label="Looking for sessions" rows={4} /> : null) : scan.sessions.length === 0 ? (
        <Empty title="No sessions found"><p>Orbyn didn’t find past sessions from your coding agents on this computer.</p><NativeButton size="sm" onClick={() => void find()}>Scan again</NativeButton></Empty>
      ) : (
        <>
          <div className="set-licence-bar">
            <span className="t3">Found {scan.sessions.length} sessions in {projects} projects</span>
            <span className="set-back-end">
              <NativeButton size="sm" disabled={busy !== null} onClick={() => setPicked(new Set(available.map(historyKey)))}>Select all</NativeButton>
              <NativeButton size="sm" disabled={busy !== null} onClick={() => void find()}>Scan again</NativeButton>
            </span>
          </div>
          <SessionPickTable
            label="Sessions"
            sessions={scan.sessions}
            picked={picked}
            disabled={busy !== null}
            canPick={(session) => session.importable && !session.thread_id}
            onToggle={(session, checked) => { const next = new Set(picked); if (checked) next.add(historyKey(session)); else next.delete(historyKey(session)); setPicked(next); }}
            project={(session) => session.thread_id ? <NativeButton size="sm" variant="ghost" onClick={() => navigate({ name: "thread", id: session.thread_id ?? "" })}>Open</NativeButton>
              : !session.importable ? (session.project_id
                ? <NativeButton size="sm" variant="ghost" onClick={() => navigate({ name: "trust", projectId: session.project_id ?? "", threadId: null })}>Trust folder</NativeButton>
                : <NativeButton size="sm" variant="ghost" disabled={busy !== null} onClick={() => void addFolder(session)}>Add folder</NativeButton>)
              : folderName(session.cwd)}
          />
          {scan.truncated ? <p className="setting-line-desc">Only the newest conversations are listed.</p> : null}
          <div className="set-tools set-tools-end">
            <NativeButton variant="primary" busy={busy === "import"} disabled={picked.size === 0 || busy !== null} onClick={() => void importPicked()}>
              Import {picked.size} {picked.size === 1 ? "session" : "sessions"}
            </NativeButton>
          </div>
        </>
      )}
    </>
  );
}
