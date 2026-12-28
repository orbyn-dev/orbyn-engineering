import { ArrowLeft } from "lucide-react";
import { useLayoutWidth, isWide } from "../../../lib/useLayout";
import { allows, hostLink, openHostLabel } from "./pullHost";
import { useEffect, useRef, useState, type ReactNode } from "react";
import type { PullRequestDetail } from "../../../api/types";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../api";
import type { useConnectionKind } from "../../../product/state/connection";
import { Button } from "../../../ui/controls";
import type { MenuItem } from "../../../ui/Menu";
import { ErrorState, Loading } from "../../../product/ui/states";
import { PageBar } from "../../../product/ui/PageBar";
import { baseChangeAllowed } from "../model/pullModel";
import { MissingPullBlock, PullDetailBlocksSkeleton, SignedOutBlock, UnreachableBlock } from "./PullDetailBlocks";
import { navigate, routeHref } from "../../../product/state/route";

export type Tab = "summary" | "guide" | "timeline" | "code" | "checks" | "run";

export const TAB_LABELS: Record<Tab, string> = { summary: "Summary", guide: "Guide", timeline: "Timeline", code: "Code", checks: "Checks", run: "Run" };

export const PAGE_LABELS: Record<Tab, string> = { summary: "Summary", guide: "Guide", timeline: "Conversation", code: "Files changed", checks: "Checks", run: "Run" };

/**
 * The heading line of the pull request page: its title, the Crew run marker when a run made it, and the sub line, as
 * `pr-detail-cards` and the other pull request frames draw them.
 */
export function PullPageHead({ title, sub, mark, actions }: { title: ReactNode; sub: ReactNode; mark?: ReactNode; actions?: ReactNode }) {
  const width = useLayoutWidth();
  return (
    <PageBar back={{ name: "pulls" }} actions={actions}>
      {!isWide(width) && width !== "phone" && <a href={routeHref({ name: "pulls" })} className="icon-btn" aria-label="Back to pull requests"><ArrowLeft size={16} aria-hidden /></a>}
      {title}
      {mark}
      <span className="pull-sub">{sub}</span>
    </PageBar>
  );
}

/** The rows of the pull request's More actions menu. */
export function pullMenuItems({
  page,
  pull,
  current,
  open,
  forge,
  connection,
  setEditing,
  setConfirm,
  setChangingBase,
  work,
  update,
  act,
  checkout,
}: {
  page: boolean;
  pull: PullRequestDetail["pull"];
  current: PullRequestDetail;
  open: boolean;
  forge: string;
  connection: ReturnType<typeof useConnectionKind>;
  setEditing(title: string | null): void;
  setConfirm(confirm: "close" | "delete_branch" | null): void;
  setChangingBase(changing: boolean): void;
  work(): Promise<void>;
  update(change: Parameters<typeof pullsApi.update>[2], done: string): Promise<void>;
  act(action: string, done: string): Promise<void>;
  checkout(worktree: boolean): Promise<void>;
}): MenuItem[] {
  const link = hostLink(current);
  return [
    ...(page
      ? [
          { label: "Edit title", onSelect: () => setEditing(pull.title) },
          { label: "Work on this", onSelect: () => void work() },
          ...(link ? [{ label: openHostLabel(forge), disabled: connection === "offline", onSelect: () => void window.open(link, "_blank", "noreferrer") }] : []),
          ...(open ? [{ label: "Close pull request", destructive: true, onSelect: () => setConfirm("close") }] : []),
        ]
      : []),
    ...(open
      ? [
          ...(allows(current, "draft") ? [pull.draft
            ? { label: "Ready for review", onSelect: () => void update({ draft: false }, "Ready for review") }
            : { label: "Convert to draft", onSelect: () => void update({ draft: true }, "Converted to draft") }] : []),
          ...(baseChangeAllowed(current) ? [{ label: "Change base branch", onSelect: () => setChangingBase(true) }] : []),
          ...(allows(current, "update_branch") ? [{ label: "Update branch", onSelect: () => void act("update_branch", "Branch updated") }] : []),
          ...(allows(current, "rebase") ? [{ label: "Update with rebase", onSelect: () => void act("rebase", "Branch rebased") }] : []),
          ...(allows(current, "maintainer_edits") ? [{
            label: current.maintainer_can_modify ? "Stop maintainer edits" : "Allow maintainer edits",
            onSelect: () =>
              void update({ maintainer_can_modify: !current.maintainer_can_modify }, "Maintainer edits changed"),
          }] : []),
        ]
      : []),
    { label: "Check out here", separatorBefore: true, onSelect: () => void checkout(false) },
    { label: "Check out in a worktree", onSelect: () => void checkout(true) },
    ...(allows(current, "revert") && pull.state === "merged"
      ? [{ label: "Revert changes", onSelect: () => void act("revert", "Revert opened") }]
      : []),
    ...(allows(current, "delete_branch") ? [{
      label: "Delete branch",
      destructive: true,
      separatorBefore: true,
      onSelect: () => setConfirm("delete_branch"),
    }] : []),
  ];
}

/** The inline form that renames the pull request. */
export function TitleForm({
  editing,
  setEditing,
  update,
}: {
  editing: string | null;
  setEditing(title: string | null): void;
  update(change: Parameters<typeof pullsApi.update>[2], done: string): Promise<void>;
}) {
  const [busy, setBusy] = useState(false);
  const saving = useRef(false);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => { input.current?.focus(); }, []);
  const cancel = () => { if (!busy && !saving.current) setEditing(null); };
  const save = async () => {
    if (saving.current || !(editing ?? "").trim()) return;
    saving.current = true;
    setBusy(true);
    try { await update({ title: editing ?? "" }, "Title saved"); setEditing(null); } catch { /* keep form open */ }
    finally { saving.current = false; setBusy(false); }
  };
  return (
    <form
      className="pull-title-form"
      onSubmit={(event) => { event.preventDefault(); void save(); }}
      onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); cancel(); } }}
    >
      <input ref={input} aria-label="Title" value={editing ?? ""} disabled={busy} autoFocus onChange={(event) => setEditing(event.target.value)} />
      <Button small tone="primary" type="submit" busy={busy} disabled={!(editing ?? "").trim()}>
        Save
      </Button>
      <Button small disabled={busy} onClick={cancel}>
        Cancel
      </Button>
    </form>
  );
}

/** The inline base branch editor shown when Change base branch is selected. */
export function BaseBranch({
  editing,
  base,
  onCancel,
  onSave,
}: {
  editing: boolean;
  base: string;
  onCancel(): void;
  onSave(base: string): void;
}) {
  if (!editing) return <>{base}</>;
  return (
    <input
      className="pull-base"
      aria-label="Base branch"
      defaultValue={base}
      key={base}
      autoFocus
      onKeyDown={(event) => {
        if (event.key === "Enter") event.currentTarget.blur();
        if (event.key === "Escape") onCancel();
      }}
      onBlur={(event) => {
        const next = event.target.value.trim();
        onCancel();
        if (next && next !== base) onSave(next);
      }}
    />
  );
}

type PageHead = (title: ReactNode, pill?: ReactNode) => ReactNode;

/** The pull request while its first read runs: the page's skeleton, or a plain loading row in the panel. */
export function pullDetailLoading({ page, number, pageHead, topNotice }: { page: boolean; number: number; pageHead: PageHead; topNotice?: ReactNode }) {
  if (page)
    return (
      <article className="pull-page" aria-label={`Pull request #${number}`}>
        {pageHead(<i className="pull-title-skel" aria-hidden />)}
        {topNotice}
        <div className="pull-page-tabs" aria-hidden>
          {(["summary", "guide", "timeline", "code", "checks"] as const).map((entry) => (
            <button key={entry} type="button" tabIndex={-1} disabled>
              {PAGE_LABELS[entry]}
            </button>
          ))}
        </div>
        <PullDetailBlocksSkeleton />
      </article>
    );
  return (
    <Loading label="Loading pull request" rows={5} />
  );
}

export function isMissingPullFailure(failure: ApiFailure): boolean {
  return failure.status === 404 || failure.status === 410 || failure.code === "not_found" || failure.code === "http_404";
}

/** The pull request when its first read failed: sign-in, missing-or-inaccessible notice, or retry on the page; an error row in the panel. */
export function pullDetailError({
  page,
  number,
  pageHead,
  topNotice,
  signedOut,
  forgeLabel,
  failure,
  onRetry,
  onBack,
}: {
  page: boolean;
  number: number;
  pageHead: PageHead;
  topNotice?: ReactNode;
  signedOut: boolean;
  forgeLabel: string;
  failure: ApiFailure;
  onRetry(): void;
  onBack?(): void;
}) {
  const missing = isMissingPullFailure(failure);
  if (page) {
    return (
      <article className="pull-page" aria-label={`Pull request #${number}`}>
        {pageHead(
          <h1 tabIndex={-1} data-page-title>
            Pull request #{number}
          </h1>,
        )}
        {topNotice}
        {signedOut ? (
          <SignedOutBlock forge={forgeLabel} number={number} onSignIn={() => navigate({ name: "settings", section: "source-control", tab: "forges" })} onLater={() => (window.history.length > 1 ? window.history.back() : navigate({ name: "pulls" }))} />
        ) : missing ? (
          <MissingPullBlock number={number} onBack={onBack} onRetry={onRetry} />
        ) : (
          <UnreachableBlock onRetry={onRetry} onBack={onBack} />
        )}
      </article>
    );
  }
  return (
    <ErrorState
      title={missing ? "Pull request unavailable" : "Couldn't load this pull request"}
      failure={missing ? new ApiFailure(failure.code, `Pull request #${number} couldn\u2019t be found or you don\u2019t have access to it.`, failure.status) : failure}
      onRetry={onRetry}
    />
  );
}
