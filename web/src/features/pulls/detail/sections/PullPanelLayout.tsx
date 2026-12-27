import { ExternalLink, GitMerge, MessageSquare, Pencil, X } from "lucide-react";
import type { ReactNode, Ref } from "react";
import type { PullRequest, PullRequestDetail } from "../../../../api/types";
import { Button, IconButton, Pill } from "../../../../ui/controls";
import { tabKeys } from "../../../../ui/tabKeys";
import { PullConversation } from "../PullConversation";
import type { Tab } from "../PullDetailParts";
import { hostName, openHostLabel, PullHost } from "../pullHost";
import { Stack } from "../PullStack";
import { Checks } from "../PullSummaryCards";
import type { usePullChecks } from "../usePullChecks";
import type { usePullReview } from "../usePullReview";

export interface PullPanelLayoutProps {
  projectId: string;
  number: number;
  current: PullRequestDetail;
  pull: PullRequest;
  open: boolean;
  canMerge: boolean;
  scoped: boolean;
  mergeable: PullRequestDetail["mergeable"];
  gate: { enabled: boolean; hint: string };
  additions: PullRequestDetail["additions"];
  deletions: PullRequestDetail["deletions"];
  files: PullRequestDetail["changed_files"];
  link: string | null;
  editing: string | null;
  setEditing: (next: string | null) => void;
  titleForm: ReactNode;
  editTitleRef?: Ref<HTMLButtonElement>;
  baseBranch: ReactNode;
  moreActions: ReactNode;
  reviewNotice: ReactNode;
  onOpen?: (number: number) => void;
  onClose?: () => void;
  tabsId: string;
  tab: Tab;
  setTab: (next: Tab) => void;
  order: readonly Tab[];
  tabs: ReactNode;
  description: ReactNode;
  people: ReactNode;
  checkList: ReturnType<typeof usePullChecks>;
  review: ReturnType<typeof usePullReview>["review"];
  other: ReactNode;
  work: () => Promise<void>;
  setConfirm: (next: "close" | "delete_branch" | null) => void;
  openMerge: () => Promise<void>;
  act: (action: string, done: string) => Promise<void>;
  dialogs: ReactNode;
}

export function PullPanelLayout({
  projectId,
  number,
  current,
  pull,
  open,
  canMerge,
  scoped,
  mergeable,
  gate,
  additions,
  deletions,
  files,
  link,
  editing,
  setEditing,
  titleForm,
  editTitleRef,
  baseBranch,
  moreActions,
  reviewNotice,
  onOpen,
  onClose,
  tabsId,
  tab,
  setTab,
  order,
  tabs,
  description,
  people,
  checkList,
  review,
  other,
  work,
  setConfirm,
  openMerge,
  act,
  dialogs,
}: PullPanelLayoutProps) {
  return (
    <PullHost.Provider value={current}>
      <article className="pull-detail" aria-label={pull.title}>
        <header className="pull-detail-head">
          <div>
            {editing !== null ? (
              titleForm
            ) : (
              <h2>
                {pull.title}{" "}
                <IconButton ref={editTitleRef} label="Edit title" onClick={() => setEditing(pull.title)}>
                  <Pencil size={12} aria-hidden />
                </IconButton>
              </h2>
            )}
            <p>
              <Pill tone={open ? "info" : pull.state === "merged" ? "accent" : "neutral"}>
                {pull.draft ? "Draft" : pull.state}
              </Pill>{" "}
              #{pull.number} · {pull.head} into {baseBranch}
              {additions !== null ? ` · +${additions} -${deletions ?? 0}, ${files ?? 0} files` : ""}
              {current.auto_merge ? " · Merges when checks pass" : ""}
            </p>
          </div>
          <span className="pull-detail-actions">
            {moreActions}
            {link ? (
              <a className="icon-btn" href={link} target="_blank" rel="noreferrer" aria-label={openHostLabel(hostName(current))}>
                <ExternalLink size={14} aria-hidden />
              </a>
            ) : null}
            {onClose ? (
              <IconButton label="Close pull request" onClick={onClose}>
                <X size={14} aria-hidden />
              </IconButton>
            ) : null}
          </span>
        </header>
        {reviewNotice}
        <Stack projectId={projectId} number={number} onOpen={onOpen} />
        <div className="pull-tabs segment" role="tablist" aria-label="Pull request" onKeyDown={(event) => tabKeys(event, (at) => setTab(order[at] ?? "summary"))}>
          {tabs}
        </div>
        <div className="pull-body" role="tabpanel" id={`${tabsId}-panel`} aria-labelledby={`${tabsId}-${tab}`}>
          {tab === "summary" ? (
            <>
              {description}
              {people}
              <Checks shared={scoped ? checkList : undefined} projectId={projectId} number={number} pull={pull} />
              <PullConversation review={review} projectId={projectId} number={number} />
            </>
          ) : (
            other
          )}
        </div>
        <footer className="pull-foot">
          <Button small icon={<MessageSquare size={14} aria-hidden />} onClick={() => void work()}>
            Work on this
          </Button>
          {open ? (
            <>
              <Button small onClick={() => setConfirm("close")}>
                Close
              </Button>
              <Button
                small
                tone="primary"
                icon={<GitMerge size={14} aria-hidden />}
                disabled={!canMerge || (scoped ? !gate.enabled : mergeable === "conflicting")}
                onClick={openMerge}
              >
                Merge
              </Button>
            </>
          ) : pull.state === "closed" ? (
            <Button small onClick={() => void act("reopen", "Reopened")}>
              Reopen
            </Button>
          ) : null}
        </footer>
        {dialogs}
      </article>
    </PullHost.Provider>
  );
}
