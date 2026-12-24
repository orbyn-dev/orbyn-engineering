import { AlertTriangle, Lock } from "lucide-react";
import { useEffect, useLayoutEffect } from "react";
import type { FileContent } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { TrustOffer } from "../../repos";
import { readThreadFile } from "../api";
import { EditorSurface } from "./EditorSurface";
import { fileKey, isDirty, saveSession, useEditorSessions } from "./editorSessions";
import { movedFromTab } from "../../../product/state/fileTabMoves";
import { clearStagedBuffer, stageBufferHandoff } from "../../../product/state/navigation/codeBufferBridge";
import { openCodeLocation } from "../../../product/state/navigation/codeNavigation";
import { useWorkspace } from "../../../product/state/workspace";
import { useUi } from "../../../product/state/ui";
import { matchingThreadWorktreeId, resolveSecondaryWorktreePath } from "../files/openInEditor";
import { endingLabel, endingsOf, toLF, withEol } from "./editorModel";
import { OpenedInFull } from "./LargeFile";

/**
 * A text file of the thread's own checkout, edited in place (editor-default, -unsaved, -conflict, -save-error). Saving goes
 * through the service's write route, which checks the path and writes only if the file is still what this edit started
 * from; nothing is saved on its own.
 */
export function FileEditor({ threadId, tabId, path, file, line, cwd, repoId, repoName, repoFolder, locked = false, openedInFull = false, onReload }: { threadId: string; tabId: string; path: string; file: FileContent; line: number | null; cwd: string; /** Another repository of the thread whose worktree holds `path`: the read, the write and the line comments carry it. */ repoId?: string; /** That repository's display name, so a line comment says where the file is. */ repoName?: string; /** The repository's unsanitized folder name on disk (never passed through `plain()`). */ repoFolder?: string; /** The worktree is locked: the file reads, and nothing is saved. */ locked?: boolean; /** editor-large: the file is over the plain read's cap and was opened in full on request, so it says it may be slow and reads again in full. */ openedInFull?: boolean; onReload(fresh: FileContent): void }) {
  const key = fileKey(threadId, cwd, path, repoId);
  const projectId = useWorkspace((state) => state.threads[threadId]?.project_id ?? "");
  // The file's permissions forbid writing (the service says so on the read), or its worktree is locked: it reads, nothing is saved.
  const frozen = locked || file.read_only === true;
  const session = useEditorSessions((state) => state.sessions[key]);
  // A session that goes missing while the file is showing (given up on a close that was then cancelled) is made again.
  const missing = session === undefined;
  // A session of this file from an earlier visit carries unsaved text; a clean one is replaced by what the file holds now.
  useLayoutEffect(() => {
    if (frozen) return;
    // A moved or renamed file's new tab takes the old tab's session: its unsaved text, revision and line stay put.
    const from = movedFromTab(tabId);
    const previous = from === undefined ? undefined : Object.values(useEditorSessions.getState().sessions).find((session) => session.tabs.includes(from) && session.threadId === threadId && session.cwd === cwd && session.repoId === repoId);
    if (previous && previous.key !== key) {
      useEditorSessions.getState().put({ ...previous, key, path, tabs: [...new Set([...previous.tabs.filter((tab) => tab !== from), tabId])] });
      useEditorSessions.getState().drop(previous.key);
      return;
    }
    const kept = useEditorSessions.getState().sessions[key];
    const tabs = [...new Set([...(kept?.tabs ?? []), tabId])];
    if (kept && isDirty(kept)) {
      useEditorSessions.getState().patch(key, { tabs, repoName: repoName ?? kept.repoName });
      return;
    }
    useEditorSessions.getState().put({
      key, threadId, cwd, path, ...(repoId === undefined ? {} : { repoId }), repoName, tabs, line,
      text: toLF(file.content), saved: toLF(file.content), ...endingsOf(file.content),
      revision: file.revision, saving: false, trouble: null,
    });
  }, [key, tabId, threadId, cwd, path, repoId, repoName, file.content, file.revision, frozen, missing, line]);
  const { patch } = useEditorSessions.getState();
  const text = session?.text ?? toLF(file.content);

  useEffect(
    () => () => {
      const now = useEditorSessions.getState().sessions[key];
      // A clean file leaves nothing behind; a dirty one keeps its text for when it is shown or reopened.
      if (!isDirty(now)) useEditorSessions.getState().drop(key);
    },
    [key],
  );
  useEffect(() => {
    useEditorSessions.getState().lock(threadId, tabId, frozen);
    return () => useEditorSessions.getState().lock(threadId, tabId, false);
  }, [threadId, tabId, frozen]);
  const trouble = session?.trouble ?? null;

  const reload = async () => {
    try {
      const fresh = repoId === undefined ? await readThreadFile(threadId, path, undefined, undefined, openedInFull) : await readThreadFile(threadId, path, undefined, repoId, openedInFull);
      patch(key, { text: toLF(fresh.content), saved: toLF(fresh.content), ...endingsOf(fresh.content), revision: fresh.revision, trouble: null });
      onReload(fresh);
    } catch (failure) {
      patch(key, { trouble: { kind: "error", reason: toFailure(failure).message } });
    }
  };
  // Keep mine: the next save overwrites what is on disk, so it starts from the revision the disk holds now.
  const keepMine = () => void saveSession(key, trouble?.kind === "conflict" ? trouble.revision : undefined);

  const dirty = session ? isDirty(session) : false;
  const ends = session ?? endingsOf(file.content);
  // editor-large: said once the file is open, under any trouble the editor has to report.
  const slow = openedInFull ? <OpenedInFull size={file.size} /> : null;
  const canOpenInCode = projectId !== "" && (cwd !== "" || repoId !== undefined);
  const openInCode = (targetLine: number, targetCol: number) => {
    void (async () => {
      const worktreePath = await resolveSecondaryWorktreePath(threadId, cwd, repoId, repoFolder ?? repoName);
      if (repoId !== undefined && !worktreePath) {
        useUi.getState().pushToast("Couldn’t open this checkout in Code.");
        return;
      }
      const worktreeId = worktreePath ? matchingThreadWorktreeId(projectId, threadId, worktreePath, repoId) : undefined;
      const liveSession = useEditorSessions.getState().sessions[key];
      let stagedIdentity: { projectId: string; repoId?: string; worktreeId?: string; worktreePath?: string; path: string } | null = null;
      if (!frozen && liveSession && isDirty(liveSession)) {
        const snapshotText = liveSession.text;
        stagedIdentity = {
          projectId,
          ...(repoId === undefined ? {} : { repoId }),
          ...(worktreeId ? { worktreeId } : {}),
          ...(worktreePath ? { worktreePath } : {}),
          path,
        };
        stageBufferHandoff({
          ...stagedIdentity,
          text: withEol(liveSession.text, liveSession.eol),
          saved: withEol(liveSession.saved, liveSession.eol),
          revision: liveSession.revision,
          onTransferred: () => {
            const latest = useEditorSessions.getState().sessions[key];
            if (latest && latest.text === snapshotText) {
              useEditorSessions.getState().drop(key);
            }
          },
        });
      }
      try {
        await openCodeLocation({
          project_id: projectId,
          path,
          line: targetLine,
          column: targetCol,
          switch_to_ide: true,
          ...(worktreeId ? { worktreeId } : {}),
          ...(worktreePath ? { worktreePath } : {}),
          ...(repoId === undefined ? {} : { repoId }),
        });
      } catch (failure) {
        if (stagedIdentity) clearStagedBuffer(stagedIdentity);
        throw failure;
      }
    })().catch(() => useUi.getState().pushToast("Couldn’t open this checkout in Code."));
  };
  if (frozen) {
    return (
      <EditorSurface
        path={path}
        viewKey={tabId}
        text={file.content}
        reveal={line}
        standing="read-only"
        {...(canOpenInCode ? { onOpenInCode: openInCode } : {})}
        banner={
          <>
            {locked ? (
              <div className="x2banner" role="status">
                <Lock size={14} aria-hidden />
                <span>This worktree is locked. Files open read-only.</span>
              </div>
            ) : file.read_only === true ? (
              <div className="x2banner" role="status">
                <Lock size={14} aria-hidden />
                <span>Read-only. This file cannot be written here.</span>
              </div>
            ) : null}
            {slow}
          </>
        }
      />
    );
  }
  return (
    <EditorSurface
      path={path}
      viewKey={tabId}
      text={text}
      eolLabel={endingLabel(ends.eol, ends.mixed)}
      reveal={line}
      {...(canOpenInCode ? { onOpenInCode: openInCode } : {})}
      comments={{ threadId, cwd, revision: session?.revision ?? file.revision, text: session?.saved ?? toLF(file.content),
        ...(repoId === undefined ? {} : { repoId }), ...(repoName === undefined ? {} : { repoName }) }}
      standing={dirty ? "unsaved" : "saved"}
      onChange={(next) => patch(key, { text: next })}
      onSave={() => void saveSession(key)}
      banner={
        trouble?.kind === "error" ? (
          <div className="ed-banner" data-tone="error" role="alert">
            <AlertTriangle size={14} aria-hidden />
            <div>
              <b>Couldn’t save {path}.</b> {trouble.reason} Your changes are still here.
            </div>
            <div className="ed-banner-end">
              <Button small onClick={() => void saveSession(key)}>
                Try again
              </Button>
            </div>
          </div>
        ) : trouble?.kind === "untrusted" && repoId !== undefined ? (
          <div className="ed-banner" data-tone="error" role="alert">
            <AlertTriangle size={14} aria-hidden />
            <div>
              <TrustOffer threadId={threadId} repoId={repoId} message={`${trouble.reason} Your changes are still here.`} onDone={() => patch(key, { trouble: null })} />
            </div>
          </div>
        ) : trouble?.kind === "endings" ? (
          <div className="ed-banner" role="alert">
            <AlertTriangle size={14} aria-hidden />
            <div>
              <b>This file mixes line endings.</b> Saving writes them all as {session?.eol ?? "LF"}.
            </div>
            <div className="ed-banner-end">
              <Button small tone="quiet" onClick={() => patch(key, { trouble: null })}>
                Cancel
              </Button>
              <Button small onClick={() => void saveSession(key, undefined, true)}>
                Save anyway
              </Button>
            </div>
          </div>
        ) : trouble?.kind === "conflict" ? (
          <div className="ed-banner" role="alert">
            <AlertTriangle size={14} aria-hidden />
            <div>
              <b>Changed on disk</b> since you opened it.
            </div>
            <div className="ed-banner-end">
              <Button small tone="quiet" onClick={keepMine}>
                Keep mine
              </Button>
              <Button small onClick={() => void reload()}>
                Reload
              </Button>
            </div>
          </div>
        ) : (
          slow
        )
      }
    />
  );
}
