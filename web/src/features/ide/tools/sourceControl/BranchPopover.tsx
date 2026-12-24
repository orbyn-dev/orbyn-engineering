import { useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, GitBranch, Plus } from "lucide-react";
import { canSendPersonKey } from "../../../../api/personKey";
import type { BranchInfo } from "../../../../api/types";
import type { ExplorerWorktree } from "../../../../generated/ExplorerWorktree";
import type { VcsStatus } from "../../../../generated/VcsStatus";
import { Button } from "../../../../ui/controls";
import { StatusPill } from "../../../../ui/native";
import { usePopover } from "../../../../ui/usePopover";
import { errorText } from "../../session/codeSession";
import { sourceControlApi } from "./sourceControlApi";
import "./sourceControl.css";

const REMOTE_BRANCH_LIMIT = 40;

function localTrackingName(remoteBranch: string): string {
  const slash = remoteBranch.indexOf("/");
  return slash > 0 ? remoteBranch.slice(slash + 1) : remoteBranch;
}

export interface BranchPopoverProps {
  row: ExplorerWorktree;
  repoId?: string;
  threadId?: string;
  vcsStatus: VcsStatus | null;
  locked: boolean;
  browserReadOnly: boolean;
  onBranchChanged(): void;
}

export function BranchPopover({
  row,
  repoId,
  threadId,
  vcsStatus,
  locked,
  browserReadOnly,
  onBranchChanged,
}: BranchPopoverProps) {
  const [open, setOpen] = useState(false);
  const [branches, setBranches] = useState<BranchInfo[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState("");
  const [actionError, setActionError] = useState("");
  const [filter, setFilter] = useState("");
  const [newBranch, setNewBranch] = useState("");
  const [busy, setBusy] = useState(false);

  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);

  const { dismiss } = usePopover({
    kind: "fields",
    root: popoverRef,
    trigger: () => triggerRef.current,
    active: open,
    onClose: () => setOpen(false),
  });

  // Clear stale branch list immediately when switching checkout thread or repository.
  useEffect(() => {
    setBranches(null);
    setLoadError("");
    setActionError("");
    setFilter("");
  }, [threadId, repoId, row.id]);

  useEffect(() => {
    if (!open || !threadId) return;
    const abort = new AbortController();
    setLoading(true);
    setLoadError("");
    setBranches(null);
    void sourceControlApi
      .listBranches(threadId, repoId, abort.signal)
      .then((list) => {
        if (!abort.signal.aborted) {
          setBranches(list);
          setLoading(false);
        }
      })
      .catch((failure) => {
        if (!abort.signal.aborted) {
          setLoadError(errorText(failure));
          setLoading(false);
        }
      });
    return () => abort.abort();
  }, [open, threadId, repoId]);

  // `refresh-status` only inspects the primary repository; never apply it to secondary repos.
  const primaryStatus = repoId ? null : vcsStatus;
  const currentBranch = primaryStatus?.branch ?? row.branch;
  const detached = primaryStatus ? primaryStatus.detached : (row.detached || !row.branch);
  const headRef = primaryStatus?.head || row.head;
  const displayLabel = currentBranch || headRef || "HEAD";
  const ahead = primaryStatus?.ahead ?? 0;
  const behind = primaryStatus?.behind ?? 0;

  const canMutate = Boolean(threadId) && !locked && !browserReadOnly && !busy && !loading && canSendPersonKey();
  const disabledNotice = browserReadOnly
    ? "Switching or creating branches requires the Orbyn desktop app."
    : locked
      ? "Branches are read-only while this checkout is locked."
      : !threadId
        ? "Start a session in this checkout to switch or create branches here."
        : null;

  const localNames = useMemo(
    () => new Set((branches ?? []).filter((item) => !item.remote).map((item) => item.name)),
    [branches],
  );

  const filtered = useMemo(() => {
    const list = branches ?? [];
    const needle = filter.trim().toLowerCase();
    const visible = needle ? list.filter((item) => item.name.toLowerCase().includes(needle)) : list;
    return {
      local: visible.filter((item) => !item.remote),
      remote: visible.filter((item) => item.remote && !item.name.endsWith("/HEAD")),
    };
  }, [branches, filter]);

  async function handleSwitch(name: string) {
    if (!threadId || !canMutate || !canSendPersonKey()) return;
    setBusy(true);
    setActionError("");
    try {
      await sourceControlApi.switchBranch(threadId, name, repoId);
      onBranchChanged();
      dismiss("select");
    } catch (failure) {
      setActionError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  async function handleCreate() {
    const trimmed = newBranch.trim();
    if (!threadId || !canMutate || !trimmed || !canSendPersonKey()) return;
    setBusy(true);
    setActionError("");
    try {
      await sourceControlApi.createBranch(threadId, trimmed, repoId);
      setNewBranch("");
      onBranchChanged();
      dismiss("select");
    } catch (failure) {
      setActionError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }

  const visibleRemotes = filtered.remote.slice(0, REMOTE_BRANCH_LIMIT);

  return (
    <div className="ide-scm-branch-wrap">
      <div className="ide-scm-branch-row">
        <button
          ref={triggerRef}
          type="button"
          className="ide-scm-branch-btn"
          aria-expanded={open}
          aria-haspopup="dialog"
          title={detached ? `Detached HEAD at ${headRef || "HEAD"}` : `Current branch: ${displayLabel}`}
          onClick={() => {
            setActionError("");
            setOpen((prev) => !prev);
          }}
        >
          <GitBranch size={13} aria-hidden="true" />
          <span className="ide-scm-branch-name">{displayLabel}</span>
          {(ahead > 0 || behind > 0) && (
            <span className="ide-scm-ahead-behind" title={`${ahead} ahead, ${behind} behind`}>
              {ahead > 0 ? `↑${ahead}` : ""}
              {behind > 0 ? ` ↓${behind}` : ""}
            </span>
          )}
          <ChevronDown size={12} className="ide-scm-branch-chev" aria-hidden="true" />
        </button>

        {detached && (
          <StatusPill
            tone="waiting"
            label="Detached HEAD"
            className="ide-scm-detached-pill"
          />
        )}
      </div>

      {open && (
        <div
          ref={popoverRef}
          className="ide-scm-branch-popover"
          role="dialog"
          aria-label="Switch or create branch"
        >
          {disabledNotice && (
            <p className="ide-scm-popover-note" role="status">{disabledNotice}</p>
          )}

          {threadId && (
            <>
              <form
                className="ide-scm-create-branch"
                onSubmit={(event) => {
                  event.preventDefault();
                  void handleCreate();
                }}
              >
                <input
                  className="code-input"
                  aria-label="New branch name"
                  placeholder="New branch name…"
                  value={newBranch}
                  disabled={!canMutate}
                  onChange={(event) => setNewBranch(event.target.value)}
                />
                <Button
                  small
                  type="submit"
                  tone="primary"
                  busy={busy}
                  disabled={!canMutate || !newBranch.trim()}
                  icon={<Plus size={12} aria-hidden />}
                >
                  Create
                </Button>
              </form>

              <input
                className="code-input"
                aria-label="Filter branches"
                placeholder="Filter branches…"
                value={filter}
                onChange={(event) => setFilter(event.target.value)}
              />

              {actionError && <p className="ide-scm-inline-error" role="alert">{actionError}</p>}
              {loadError && <p className="ide-scm-inline-error" role="alert">{loadError}</p>}
              {loading && !branches && <p className="ide-scm-popover-note" role="status">Loading branches…</p>}

              {branches && (
                <div className="ide-scm-branch-list">
                  {filtered.local.length === 0 && filtered.remote.length === 0 && (
                    <p className="ide-scm-popover-note">No matching branches.</p>
                  )}

                  {filtered.local.length > 0 && (
                    <div className="ide-scm-branch-group">
                      <span className="ide-scm-branch-group-label">Local</span>
                      {filtered.local.map((branch) => (
                        <button
                          key={`local:${branch.name}`}
                          type="button"
                          className="ide-scm-branch-option"
                          data-current={branch.current ? "true" : undefined}
                          disabled={branch.current || !canMutate}
                          onClick={() => void handleSwitch(branch.name)}
                        >
                          <span className="ide-scm-branch-option-name">{branch.name}</span>
                          {branch.current && <Check size={13} aria-hidden="true" />}
                        </button>
                      ))}
                    </div>
                  )}

                  {visibleRemotes.length > 0 && (
                    <div className="ide-scm-branch-group">
                      <span className="ide-scm-branch-group-label">Remote</span>
                      {visibleRemotes.map((branch) => {
                        const trackName = localTrackingName(branch.name);
                        const existsLocally = localNames.has(trackName);
                        return (
                          <button
                            key={`remote:${branch.name}`}
                            type="button"
                            className="ide-scm-branch-option"
                            disabled={!canMutate || existsLocally}
                            title={
                              existsLocally
                                ? `Local branch "${trackName}" already exists — switch to it under Local.`
                                : `Check out local tracking branch "${trackName}" from ${branch.name}`
                            }
                            onClick={() => void handleSwitch(trackName)}
                          >
                            <span className="ide-scm-branch-option-name">{branch.name}</span>
                          </button>
                        );
                      })}
                      {filtered.remote.length > REMOTE_BRANCH_LIMIT && (
                        <p className="ide-scm-popover-note">
                          Showing {REMOTE_BRANCH_LIMIT} of {filtered.remote.length} remote branches — filter to narrow.
                        </p>
                      )}
                    </div>
                  )}
                </div>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}
