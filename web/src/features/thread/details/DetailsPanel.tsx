import { useState, type ReactNode } from "react";
import type { Project, Thread } from "../../../api/types";
import { resolveModel, useEngineModels } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { detailsMenuItems } from "../../../product/ui/details";
import { Menu } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { Button } from "../../../ui/controls";
import { EngineNote } from "../../cursorthread";
import { IssuesRow } from "../../issues";
import { ToolsRow } from "../../tools";
import { useThreadBranch } from "../../workspace";
import { BranchRow } from "../header/GitControl";
import { OpenInEditor } from "../header/OpenInEditor";
import { PullsRow } from "../header/PullChip";
import { ThreadAutomations } from "../banners/ThreadAutomations";
import { DetailsDismiss } from "./DetailsDismiss";
import { ChangesRow, LimitsRow, ScriptsRow, ServersRow, UsageRow, useDetailsLoads } from "./DetailsRows";

const noopDismiss = () => undefined;

/** The row that stands where the ones that could not be read would be. */
function ReadError({ onRetry }: { onRetry(): void }) {
  return (
    <div className="dbanner" role="alert">
      <span>Couldn’t read the details.</span>
      <span className="sp" />
      <Button small tone="quiet" onClick={onRetry}>
        Try again
      </Button>
    </div>
  );
}

/**
 * The thread's details rendered inline inside the right panel's Details tab.
 * One row for each setting turned on in Settings › General › Rows; a row with nothing to show says so
 * rather than disappearing. A right-click opens the Rows menu.
 */
export function DetailsPanel({ thread, project }: { thread: Thread; project: Project | null }) {
  const hidden = useUi((state) => state.detailsHidden);
  const shows = (row: string) => !hidden.includes(row);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const loads = useDetailsLoads(thread.id, shows, project?.trusted ?? true);
  const projectBranch = useWorkspace(
    (state) => state.managed.data?.targets.find((target) => target.project_id === thread.project_id)?.branch ?? null,
  );
  const liveBranch = useThreadBranch(thread);
  const branch = liveBranch ?? thread.worktree?.branch ?? projectBranch;
  const matchedEngine = useWorkspace(
    (state) => state.engines.data?.find((entry) => entry.id === thread.engine) ?? null,
  );
  const engineName = matchedEngine?.name ?? thread.engine;
  const modelName = resolveModel(useEngineModels(thread.engine), thread.model)?.label ?? thread.model;

  /** The error row takes the place of the first row that failed; the rest of what failed goes with it. */
  const read = (row: string, node: ReactNode) => {
    if (!loads.failed.includes(row)) return shows(row) ? node : null;
    return loads.failed[0] === row ? <ReadError key="read-error" onRetry={loads.retry} /> : null;
  };

  return (
    <div className="details-panel">
      <DetailsDismiss.Provider value={noopDismiss}>
        <div
          className="dcard"
          role="group"
          aria-label="Thread details"
          onContextMenu={(event) => {
            event.preventDefault();
            setMenu({ x: event.clientX, y: event.clientY });
          }}
        >
          <Presence>
            {menu ? (
              <Menu
                {...menu}
                label="Thread details rows"
                items={detailsMenuItems()}
                onClose={() => setMenu(null)}
              />
            ) : null}
          </Presence>
          {branch && shows("branch") ? <BranchRow thread={thread} branch={branch} /> : null}
          {read("changes", <ChangesRow diff={loads.diff} untrusted={loads.untrusted} />)}
          {shows("pulls") ? <PullsRow thread={thread} /> : null}
          {shows("issues") ? <IssuesRow thread={thread} /> : null}
          {shows("automations") ? <ThreadAutomations threadId={thread.id} /> : null}
          {shows("tools") ? <ToolsRow thread={thread} /> : null}
          {read("servers", <ServersRow threadId={thread.id} servers={loads.servers} />)}
          {shows("limits") ? <LimitsRow threadId={thread.id} engine={thread.engine} /> : null}
          {shows("usage") ? <UsageRow threadId={thread.id} /> : null}
          {read("scripts", <ScriptsRow threadId={thread.id} scripts={loads.scripts} />)}
          {/* Every engine has this row; one the service has a notice for adds it once answered. A note, not a row to turn off. */}
          <EngineNote
            projectId={thread.project_id}
            engine={thread.engine}
            engineName={engineName}
            engineIdentity={matchedEngine}
            modelName={modelName}
          />
          {shows("editor") ? <OpenInEditor threadId={thread.id} /> : null}
        </div>
      </DetailsDismiss.Provider>
    </div>
  );
}
