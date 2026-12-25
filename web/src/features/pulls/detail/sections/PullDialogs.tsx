import { useState } from "react";
import type { PullRequest, PullRequestDetail } from "../../../../api/types";
import { ForgeIdentityBanner } from "../../../../product/ui/forge-identity/ForgeIdentityBanner";
import { ConfirmDialog } from "../../../../ui/Dialog";
import { Menu, type MenuItem } from "../../../../ui/Menu";
import { Presence } from "../../../../ui/Presence";
import { MergeDialog } from "../MergeDialog";
import { usePullRepo } from "../pullRepo";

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
  const repoId = usePullRepo();
  const [confirmBlocked, setConfirmBlocked] = useState(false);
  return (
    <>
      {confirm ? (
        <ConfirmDialog
          title={confirm === "close" ? `Close #${number} without merging?` : "Delete the branch?"}
          confirmLabel={confirm === "close" ? "Close pull request" : "Delete branch"}
          tone="danger"
          confirmDisabled={confirmBlocked}
          cancelFocus
          onClose={() => setConfirm(null)}
          onConfirm={() => onConfirmAction(confirm)}
        >
          <ForgeIdentityBanner
            projectId={projectId}
            repoId={repoId}
            onBlockedChange={setConfirmBlocked}
            onManageAccounts={() => setConfirm(null)}
          />
          <p>{confirm === "close" ? `“${pull.title}” can be reopened later.` : `${pull.head} is deleted from the forge.`}</p>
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
