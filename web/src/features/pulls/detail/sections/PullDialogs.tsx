import type { PullRequest, PullRequestDetail } from "../../../../api/types";
import { ConfirmDialog } from "../../../../ui/Dialog";
import { Menu, type MenuItem } from "../../../../ui/Menu";
import { Presence } from "../../../../ui/Presence";
import { MergeDialog } from "../MergeDialog";

export interface PullDialogsProps {
  projectId: string;
  number: number;
  page: boolean;
  pull: PullRequest;
  current: PullRequestDetail;
  confirm: "close" | "delete_branch" | null;
  setConfirm: (next: "close" | "delete_branch" | null) => void;
  merging: boolean;
  setMerging: (next: boolean) => void;
  method: string;
  menu: { x: number; y: number } | null;
  setMenu: (next: { x: number; y: number } | null) => void;
  items: MenuItem[];
  onConfirmAction: (action: "close" | "delete_branch") => Promise<void>;
  onStale: () => void;
  onMerged: () => void;
}

export function PullDialogs({
  projectId,
  number,
  page,
  pull,
  current,
  confirm,
  setConfirm,
  merging,
  setMerging,
  method,
  menu,
  setMenu,
  items,
  onConfirmAction,
  onStale,
  onMerged,
}: PullDialogsProps) {
  return (
    <>
      {confirm ? (
        <ConfirmDialog
          title={confirm === "close" ? `Close #${number}?` : "Delete the branch?"}
          confirmLabel={confirm === "close" ? "Close pull request" : "Delete branch"}
          tone="danger"
          cancelFocus
          onClose={() => setConfirm(null)}
          onConfirm={() => onConfirmAction(confirm)}
        >
          <p>{confirm === "close" ? `${pull.title} is closed without merging. It can be reopened.` : `${pull.head} is deleted from the forge.`}</p>
        </ConfirmDialog>
      ) : null}
      {merging ? (
        <MergeDialog
          projectId={projectId}
          initialMethod={method}
          onStale={onStale}
          fixedMethod={page}
          detail={current}
          onClose={() => setMerging(false)}
          onMerged={onMerged}
        />
      ) : null}
      <Presence>{menu ? <Menu x={menu.x} y={menu.y} label="Pull request actions" items={items} onClose={() => setMenu(null)} /> : null}</Presence>
    </>
  );
}
