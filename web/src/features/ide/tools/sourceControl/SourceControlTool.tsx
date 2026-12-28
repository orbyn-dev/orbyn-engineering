import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useStore } from "zustand";
import { X } from "lucide-react";
import { canSendPersonKey } from "../../../../api/personKey";
import type { ExplorerWorktree } from "../../../../generated/ExplorerWorktree";
import type { FileDiff } from "../../../../generated/FileDiff";
import type { VcsStatus } from "../../../../generated/VcsStatus";
import { AWAKE, useRefreshOn } from "../../../../lib/dataRefresh";
import { PLANS } from "../../../../product/git/plans";
import { useWorkspace } from "../../../../product/state/workspace";
import { Button, IconButton } from "../../../../ui/controls";
import { GitActionDialog } from "../../../panels";
import { dirty, errorText, type CodeSession } from "../../session/codeSession";
import type { FileHandoff } from "../useFileHandoff";
import { BranchPopover } from "./BranchPopover";
import { ChangeSection } from "./ChangeSection";
import { CommitComposer, DiscardConfirmDialog, NonGitEmptyState, ScmHeading } from "./SourceControlPanels";
import {
  bumpSessionVersion, checkoutChanges, discardWorktreeFile, gitActionFailure,
  resolveCheckoutThreadId, sourceControlApi, type DiffScope,
} from "./sourceControlApi";
import "./sourceControl.css";

export interface SourceControlToolProps {
  session: CodeSession;
  locked: boolean;
  reveal(): void;
  refreshCheckout?(): void;
  files?: FileHandoff;
  row?: ExplorerWorktree;
  git?: boolean;
  agentLocked?: boolean;
  browserReadOnly?: boolean;
  diffScope?: DiffScope;
  sharedBusy?: boolean;
  runExclusive?<T>(task: () => Promise<T>): Promise<T | undefined>;
  onOpenDiff?(file: FileDiff, scope: DiffScope): void;
  onDiffListsLoaded?(staged: FileDiff[], worktree: FileDiff[], hint?: { path: string; preferredScope: DiffScope }): void;
}

type SyncOp = "fetch" | "pull" | "push" | "commit" | "init" | null;
const EMPTY_FILES: FileDiff[] = [];

export function SourceControlTool({
  session,
  locked,
  reveal,
  refreshCheckout,
  files,
  row,
  git = true,
  agentLocked = false,
  browserReadOnly: browserReadOnlyProp,
  diffScope = "worktree",
  sharedBusy = false,
  runExclusive,
  onOpenDiff,
  onDiffListsLoaded,
}: SourceControlToolProps) {
  const version = useStore(session.store, (s) => s.version);
  const activeDiffPath = useStore(session.store, (s) => s.diff?.path ?? null);

  const browserReadOnly = browserReadOnlyProp ?? !canSendPersonKey();
  const effectivelyLocked = locked || agentLocked || browserReadOnly;
  const isSecondaryRepo = Boolean(session.root.repoId);
  const threadId = resolveCheckoutThreadId(row, files?.target);
  const workspaceThread = useWorkspace((state) => (threadId ? state.threads[threadId] : undefined));

  const [changes, setChanges] = useState<[FileDiff[], FileDiff[]] | null>(null);
  const [reloadTick, setReloadTick] = useState(0);
  const [loadError, setLoadError] = useState("");
  const [actionError, setActionError] = useState("");
  const [syncNotice, setSyncNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const [syncOp, setSyncOp] = useState<SyncOp>(null);
  const [vcsStatus, setVcsStatus] = useState<VcsStatus | null>(null);
  const [commitMessage, setCommitMessage] = useState("");
  const [stagedCollapsed, setStagedCollapsed] = useState(false);
  const [changesCollapsed, setChangesCollapsed] = useState(false);
  const [discardTarget, setDiscardTarget] = useState<FileDiff | null>(null);
  const [discardBusy, setDiscardBusy] = useState(false);
  const [discardError, setDiscardError] = useState("");
  const [dialogPlanOpen, setDialogPlanOpen] = useState(false);

  const pendingHintRef = useRef<{ path: string; preferredScope: DiffScope } | undefined>(undefined);
  const syncCallbackRef = useRef(onDiffListsLoaded);
  syncCallbackRef.current = onDiffListsLoaded;
  const inFlightRef = useRef<AbortController | null>(null);
  const queuedReloadRef = useRef(false);

  useEffect(() => {
    setVcsStatus(null);
    setSyncNotice("");
    setLoadError("");
    setActionError("");
  }, [session, row?.id, session.root.repoId]);

  useEffect(() => {
    if (!workspaceThread) setDialogPlanOpen(false);
  }, [workspaceThread]);

  const runDiffLoad = useCallback(() => {
    if (!git) return;
    if (inFlightRef.current) {
      queuedReloadRef.current = true;
      return;
    }
    const abort = new AbortController();
    inFlightRef.current = abort;
    queuedReloadRef.current = false;
    const loadHint = pendingHintRef.current;
    setLoadError("");
    void Promise.all([session.api.diff("staged", abort.signal), session.api.diff("worktree", abort.signal)])
      .then(([rawStaged, rawWorktree]) => {
        if (abort.signal.aborted) return;
        const staged = checkoutChanges(rawStaged);
        const worktree = checkoutChanges(rawWorktree);
        setChanges([staged, worktree]);
        if (loadHint && pendingHintRef.current === loadHint) pendingHintRef.current = undefined;
        syncCallbackRef.current?.(staged, worktree, loadHint);
      })
      .catch((failure) => {
        if (abort.signal.aborted) return;
        if (!queuedReloadRef.current) {
          if (loadHint && pendingHintRef.current === loadHint) pendingHintRef.current = undefined;
          setChanges(null);
          setLoadError("Couldn’t read changes. " + errorText(failure));
        }
      })
      .finally(() => {
        if (inFlightRef.current !== abort) return;
        inFlightRef.current = null;
        if (!abort.signal.aborted && queuedReloadRef.current) {
          queuedReloadRef.current = false;
          runDiffLoad();
        }
      });
  }, [git, session]);

  // Live FS/VCS refresh matching ExplorerTool; never wipes an active actionError.
  useRefreshOn(
    git ? (what) => what === `explorer:${session.root.projectId}` || what === "explorer" || what === AWAKE : undefined,
    () => setReloadTick((tick) => tick + 1),
  );

  useEffect(() => {
    if (!git) { setChanges(null); setLoadError(""); }
    return () => {
      inFlightRef.current?.abort();
      inFlightRef.current = null;
      queuedReloadRef.current = false;
      pendingHintRef.current = undefined;
    };
  }, [git, session]);

  useEffect(() => { runDiffLoad(); }, [runDiffLoad, version, reloadTick]);

  const stagedFiles = changes?.[0] ?? EMPTY_FILES;
  const worktreeFiles = changes?.[1] ?? EMPTY_FILES;
  const totalChanges = stagedFiles.length + worktreeFiles.length;
  const hasConflicts = useMemo(
    () => stagedFiles.some((f) => f.status === "conflicted") || worktreeFiles.some((f) => f.status === "conflicted"),
    [stagedFiles, worktreeFiles],
  );

  const primaryVcsStatus = isSecondaryRepo ? null : vcsStatus;
  const checkoutBranch = primaryVcsStatus?.branch ?? row?.branch ?? null;
  const detached = primaryVcsStatus ? primaryVcsStatus.detached : Boolean(row?.detached || (row && !row.branch));
  const disabledReason = browserReadOnly
    ? "Requires the Orbyn desktop app."
    : agentLocked
      ? "Read-only while an agent run is active on this checkout."
      : locked
        ? "This checkout is read-only."
        : undefined;

  const anyBusy = busy || sharedBusy || syncOp !== null;
  const canMutate = !effectivelyLocked && !anyBusy && canSendPersonKey();

  const runWithLock = useCallback(
    async (task: () => Promise<void>) => {
      if (runExclusive) await runExclusive(task);
      else await task();
    },
    [runExclusive],
  );

  const handleOpenDiff = useCallback(
    (file: FileDiff, scope: DiffScope) => {
      if (onOpenDiff) {
        onOpenDiff(file, scope);
      } else {
        session.store.setState({ diff: file });
        reveal();
      }
    },
    [onOpenDiff, session, reveal],
  );

  const handleOpenFile = useCallback(
    (path: string) => {
      void session.open(path, true);
      reveal();
    },
    [session, reveal],
  );

  async function runExclusiveSyncOp(op: Exclude<SyncOp, null>, task: () => Promise<void>) {
    await runWithLock(async () => {
      setSyncOp(op);
      setActionError("");
      setSyncNotice("");
      try {
        await task();
      } catch (failure) {
        setActionError(errorText(failure));
      } finally {
        setSyncOp(null);
      }
    });
  }

  async function handleInitGit() {
    if (effectivelyLocked || anyBusy || isSecondaryRepo || !canSendPersonKey()) return;
    await runExclusiveSyncOp("init", async () => {
      const updated = await sourceControlApi.initProjectGit(session.root.projectId);
      useWorkspace.getState().putProject(updated);
      setSyncNotice("Initialized Git repository.");
      refreshCheckout?.();
    });
  }

  async function stageFile(file: FileDiff, staged: boolean) {
    if (!canMutate) return;
    await runWithLock(async () => {
      setBusy(true);
      setActionError("");
      setSyncNotice("");
      try {
        await session.api.stage({ path: file.path, staged });
        pendingHintRef.current = { path: file.path, preferredScope: staged ? "staged" : "worktree" };
        bumpSessionVersion(session);
      } catch (failure) {
        setActionError(errorText(failure));
      } finally {
        setBusy(false);
      }
    });
  }

  async function stageAll(staged: boolean) {
    if (!canMutate) return;
    const targets = staged ? worktreeFiles : stagedFiles;
    if (targets.length === 0) return;
    await runWithLock(async () => {
      setBusy(true);
      setActionError("");
      setSyncNotice("");
      try {
        for (const file of targets) {
          await session.api.stage({ path: file.path, staged });
        }
        if (activeDiffPath && targets.some((file) => file.path === activeDiffPath)) {
          pendingHintRef.current = { path: activeDiffPath, preferredScope: staged ? "staged" : "worktree" };
        }
        bumpSessionVersion(session);
      } catch (failure) {
        setActionError(errorText(failure));
        bumpSessionVersion(session);
      } finally {
        setBusy(false);
      }
    });
  }

  async function confirmDiscard() {
    if (!discardTarget || !canMutate) return;
    const target = discardTarget;
    await runWithLock(async () => {
      setDiscardBusy(true);
      setDiscardError("");
      try {
        await discardWorktreeFile(session, target);
        setDiscardTarget(null);
        pendingHintRef.current = { path: target.path, preferredScope: "worktree" };
        bumpSessionVersion(session);
      } catch (failure) {
        setDiscardError(errorText(failure));
      } finally {
        setDiscardBusy(false);
      }
    });
  }

  async function handleFetchStatus() {
    if (!threadId || isSecondaryRepo || syncOp !== null) return;
    setSyncOp("fetch");
    setActionError("");
    setSyncNotice("");
    try {
      const next = await sourceControlApi.refreshVcsStatus(threadId);
      setVcsStatus(next);
      setSyncNotice(
        next.upstream
          ? next.ahead === 0 && next.behind === 0
            ? `Up to date with ${next.upstream}.`
            : `${next.ahead} ahead, ${next.behind} behind ${next.upstream}.`
          : "Branch status refreshed (no upstream configured).",
      );
      setReloadTick((tick) => tick + 1);
    } catch (failure) {
      setActionError(errorText(failure));
    } finally {
      setSyncOp(null);
    }
  }

  async function handlePull() {
    if (effectivelyLocked || anyBusy || !row?.is_main || isSecondaryRepo || detached || !canSendPersonKey()) return;
    await runExclusiveSyncOp("pull", async () => {
      const result = await sourceControlApi.pullProject(session.root.projectId);
      setSyncNotice(
        result.status === "pulled"
          ? `Pulled ${result.upstream} into ${result.branch}.`
          : `${result.branch} is already up to date with ${result.upstream}.`,
      );
      refreshCheckout?.();
      setReloadTick((tick) => tick + 1);
    });
  }

  async function handlePush() {
    if (effectivelyLocked || anyBusy || !threadId || detached || !canSendPersonKey()) return;
    await runExclusiveSyncOp("push", async () => {
      const result = await sourceControlApi.runGitAction(threadId, {
        push: true,
        ...(session.root.repoId ? { repo_id: session.root.repoId } : {}),
      });
      const failed = gitActionFailure(result);
      if (failed) setActionError(failed);
      else {
        setSyncNotice(result.notice || "Pushed current branch to origin.");
        refreshCheckout?.();
        setReloadTick((tick) => tick + 1);
      }
    });
  }

  async function handleCommit() {
    const trimmed = commitMessage.trim();
    if (!canMutate || !threadId || !trimmed || totalChanges === 0 || hasConflicts || detached) return;
    await runExclusiveSyncOp("commit", async () => {
      const result = await sourceControlApi.runGitAction(threadId, {
        commit_message: trimmed,
        push: false,
        ...(session.root.repoId ? { repo_id: session.root.repoId } : {}),
      });
      const failed = gitActionFailure(result);
      if (failed) setActionError(failed);
      else {
        setCommitMessage("");
        setSyncNotice(result.notice || "Changes committed.");
        refreshCheckout?.();
        setReloadTick((tick) => tick + 1);
      }
    });
  }

  if (!git) {
    const initDisabled = effectivelyLocked || anyBusy || isSecondaryRepo;
    const initNote = row?.is_subfolder
      ? "This folder sits inside a parent Git checkout. Open the repository root to use Source Control."
      : browserReadOnly
        ? "Initializing a Git repository requires the Orbyn desktop app."
        : agentLocked
          ? "Wait for the active run on this checkout to finish before initializing Git."
          : locked
            ? "This folder is currently read-only."
            : isSecondaryRepo
              ? "Git initialization is only available for the primary project folder."
              : null;

    return (
      <NonGitEmptyState
        isSubfolder={Boolean(row?.is_subfolder)}
        initNote={initNote}
        error={actionError}
        syncNotice={syncNotice}
        initBusy={syncOp === "init"}
        initDisabled={initDisabled}
        onInitGit={() => void handleInitGit()}
        onRefresh={refreshCheckout ?? (() => setReloadTick((tick) => tick + 1))}
      />
    );
  }

  const canPull = !effectivelyLocked && !anyBusy && Boolean(row?.is_main) && !isSecondaryRepo && !detached && canSendPersonKey();
  const pullTip = disabledReason
    ?? (detached
      ? "Switch to a branch before pulling."
      : !row?.is_main || isSecondaryRepo
        ? "Pull is available on the primary checkout."
        : "Pull fast-forward from upstream");

  const canPush = !effectivelyLocked && !anyBusy && Boolean(threadId) && !detached && canSendPersonKey();
  const pushTip = disabledReason
    ?? (detached
      ? "Switch to a branch before pushing."
      : !threadId
        ? "Start a session in this checkout to push from Source Control."
        : "Push current branch to origin");

  const canFetch = Boolean(threadId) && !isSecondaryRepo && syncOp === null;
  const fetchTip = isSecondaryRepo
    ? "Status fetch is only available on the primary repository."
    : !threadId
      ? "Start a session in this checkout to refresh remote tracking status."
      : "Refresh branch and ahead/behind status";

  const canCommit = canMutate && Boolean(threadId) && Boolean(commitMessage.trim()) && totalChanges > 0 && !hasConflicts && !detached;
  const commitGuidance = disabledReason
    ?? (!threadId
      ? "Start a session in this checkout to commit from Source Control."
      : detached
        ? "Detached HEAD — switch to or create a branch before committing."
        : hasConflicts
          ? "Resolve merge conflicts before committing."
          : worktreeFiles.length > 0
            ? "Commits all changes in this checkout."
            : null);

  const discardDocDirty = discardTarget
    ? Boolean(session.find(discardTarget.path) && dirty(session.find(discardTarget.path)!))
    : false;

  return (
    <div className="ide-scm-root">
      <ScmHeading
        syncOp={syncOp}
        canFetch={canFetch}
        fetchTip={fetchTip}
        onFetch={() => void handleFetchStatus()}
        canPull={canPull}
        pullTip={pullTip}
        onPull={() => void handlePull()}
        canPush={canPush}
        pushTip={pushTip}
        onPush={() => void handlePush()}
        onRefresh={() => {
          if (refreshCheckout) refreshCheckout();
          else bumpSessionVersion(session);
          setReloadTick((tick) => tick + 1);
        }}
      />

      {row && (
        <BranchPopover
          row={row}
          repoId={session.root.repoId}
          threadId={threadId}
          vcsStatus={primaryVcsStatus}
          locked={effectivelyLocked}
          browserReadOnly={browserReadOnly}
          onBranchChanged={() => {
            setVcsStatus(null);
            refreshCheckout?.();
            setReloadTick((tick) => tick + 1);
          }}
        />
      )}

      <CommitComposer
        message={commitMessage}
        onChange={setCommitMessage}
        onCommit={() => void handleCommit()}
        canCommit={canCommit}
        committing={syncOp === "commit"}
        inputDisabled={effectivelyLocked || !threadId || syncOp === "commit"}
        guidance={commitGuidance}
        showPushPr={Boolean(workspaceThread)}
        pushPrDisabled={effectivelyLocked || anyBusy || detached}
        onOpenPushPr={() => setDialogPlanOpen(true)}
      />

      {syncNotice && (
        <div className="ide-scm-notice-bar" role="status">
          <span>{syncNotice}</span>
        </div>
      )}

      {actionError && (
        <div className="ide-scm-error-box" role="alert">
          <div className="ide-scm-error-head">
            <p>{actionError}</p>
            <IconButton label="Dismiss error" onClick={() => setActionError("")}>
              <X size={13} aria-hidden />
            </IconButton>
          </div>
          <Button
            small
            disabled={anyBusy}
            onClick={() => {
              setActionError("");
              setReloadTick((tick) => tick + 1);
            }}
          >
            Retry
          </Button>
        </div>
      )}

      {loadError && (
        <div className="ide-scm-error-box" role="alert">
          <p>{loadError}</p>
          <Button small disabled={anyBusy} onClick={() => setReloadTick((tick) => tick + 1)}>
            Retry
          </Button>
        </div>
      )}

      {!changes && !loadError && <p role="status">Reading changes…</p>}
      {changes && totalChanges === 0 && !loadError && <p className="ide-scm-clean">Working tree clean</p>}

      {changes && totalChanges > 0 && (
        <div className="ide-scm-sections">
          {stagedFiles.length > 0 && (
            <ChangeSection
              scope="staged"
              title="Staged Changes"
              files={stagedFiles}
              collapsed={stagedCollapsed}
              onToggleCollapse={() => setStagedCollapsed((prev) => !prev)}
              activeDiffPath={activeDiffPath}
              activeDiffScope={diffScope}
              canMutate={canMutate}
              disabledReason={disabledReason}
              onSelectFile={handleOpenDiff}
              onOpenFile={handleOpenFile}
              onToggleStageFile={(file, staged) => void stageFile(file, staged)}
              onToggleStageAll={(staged) => void stageAll(staged)}
            />
          )}

          {worktreeFiles.length > 0 && (
            <ChangeSection
              scope="worktree"
              title="Changes"
              files={worktreeFiles}
              collapsed={changesCollapsed}
              onToggleCollapse={() => setChangesCollapsed((prev) => !prev)}
              activeDiffPath={activeDiffPath}
              activeDiffScope={diffScope}
              canMutate={canMutate}
              disabledReason={disabledReason}
              onSelectFile={handleOpenDiff}
              onOpenFile={handleOpenFile}
              onToggleStageFile={(file, staged) => void stageFile(file, staged)}
              onToggleStageAll={(staged) => void stageAll(staged)}
              onRequestDiscard={(file) => {
                setDiscardError("");
                setDiscardTarget(file);
              }}
            />
          )}
        </div>
      )}

      {discardTarget && (
        <DiscardConfirmDialog
          target={discardTarget}
          busy={discardBusy}
          locked={effectivelyLocked}
          dirtyInEditor={discardDocDirty}
          error={discardError}
          onCancel={() => {
            setDiscardTarget(null);
            setDiscardError("");
          }}
          onConfirm={() => void confirmDiscard()}
        />
      )}

      {dialogPlanOpen && workspaceThread && (
        <GitActionDialog
          thread={workspaceThread}
          plan={PLANS[2]!.plan}
          checkoutBranch={checkoutBranch}
          repo={session.root.repoId ? { id: session.root.repoId, name: row?.name ?? session.root.repoId } : undefined}
          onClose={() => {
            setDialogPlanOpen(false);
            refreshCheckout?.();
            setReloadTick((tick) => tick + 1);
          }}
        />
      )}
    </div>
  );
}
