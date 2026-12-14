import type { JSX } from "react";
import type { BrowserTakeoverStatus } from "../../../generated/BrowserTakeoverStatus";
import type { CrewRoleGrant } from "../../../generated/CrewRoleGrant";
import type { CrewRoleWorkspace } from "../../../generated/CrewRoleWorkspace";
import type { CrewWorkspacesState } from "../../../generated/CrewWorkspacesState";
import type { RoleGrantScope } from "../../../generated/RoleGrantScope";
import type { WorkspaceRole } from "../../../generated/WorkspaceRole";
import "./nextgen.css";

export interface WorkspacesCardProps {
  state: CrewWorkspacesState;
  onRevokeGrant?: (grant: CrewRoleGrant) => void;
  onTakeControl?: (workspaceId: string) => void;
  onReleaseControl?: (workspaceId: string) => void;
  onTeardownWorkspace?: (workspace: CrewRoleWorkspace) => void;
  disabled?: boolean;
}

const ROLE_LABELS: Record<WorkspaceRole, string> = {
  frontend: "Builder",
  backend: "Backend",
  designer: "Designer",
  qa: "QA",
  reviewer: "Reviewer",
  delivery: "Previewer",
};

const SCOPE_LABELS: Record<RoleGrantScope, string> = {
  read: "Read",
  write: "Write",
  deploy_preview: "Deploy preview",
};

function scopeTagClass(scope: RoleGrantScope): string {
  return scope === "deploy_preview" ? "cng-tag cng-tag-amber" : "cng-tag";
}

function formatWorkspaceLocation(ws: CrewRoleWorkspace): string {
  return ws.worktreePath ?? ws.browserProfileId ?? ws.id;
}

/** Pass 614 (`crew-workspaces-takeover`): Role-scoped workspaces, expiring grants & live browser takeover. */
export function WorkspacesCard({
  state,
  onRevokeGrant,
  onTakeControl,
  onReleaseControl,
  onTeardownWorkspace,
  disabled = false,
}: WorkspacesCardProps): JSX.Element {
  const activeWorkspaces = state.workspaces.filter((ws) => ws.status !== "torn_down");
  const activeGrants = state.grants.filter((grant) => !grant.revokedAt);
  const takeovers: BrowserTakeoverStatus[] =
    state.takeovers.length > 0
      ? state.takeovers
      : activeWorkspaces.slice(0, 1).map((ws) => ({
          workspaceId: ws.id,
          active: ws.status === "paused_for_takeover",
          epoch: 1n,
          secretInDom: false,
        }));

  return (
    <section className="cng-section" aria-label="Role-scoped workspaces and browser takeover">
      <div className="cng-card cng-card-surface">
        <div className="cng-line">
          <h3 className="cng-title">Role-scoped workspaces</h3>
          <span className="cng-tag cng-tag-muted">
            {activeGrants.length} isolated {activeGrants.length === 1 ? "grant" : "grants"}
          </span>
        </div>

        {activeWorkspaces.length > 0 ? (
          <div className="cng-strip">
            {activeWorkspaces.map((ws) => (
              <div key={ws.id} className="cng-ws">
                <div className="cng-line">
                  <strong>{ROLE_LABELS[ws.role]}</strong>
                  {onTeardownWorkspace ? (
                    <button
                      type="button"
                      className="cng-btn cng-btn-quiet"
                      disabled={disabled}
                      onClick={() => onTeardownWorkspace(ws)}
                    >
                      Teardown
                    </button>
                  ) : null}
                </div>
                <span className="cng-mono">{formatWorkspaceLocation(ws)}</span>
                <span className={ws.status === "paused_for_takeover" ? "cng-tag cng-tag-amber" : "cng-tag cng-tag-muted"}>
                  {ws.status === "paused_for_takeover" ? "Paused for takeover" : `Active · ${ws.memoryBudgetMb} MB`}
                </span>
              </div>
            ))}
          </div>
        ) : (
          <p className="cng-muted">No active role workspaces.</p>
        )}

        {state.grants.length > 0 ? (
          <div className="cng-table-wrap">
            <table className="cng-table" aria-label="Expiring role grants">
              <thead>
                <tr>
                  <th scope="col">Role &amp; workspace</th>
                  <th scope="col">Grant</th>
                  <th scope="col">Expiry TTL</th>
                  <th scope="col">Action</th>
                </tr>
              </thead>
              <tbody>
                {state.grants.map((grant) => {
                  const revoked = Boolean(grant.revokedAt);
                  return (
                    <tr key={grant.id}>
                      <th scope="row">
                        {ROLE_LABELS[grant.role]} · <span className="cng-mono">{grant.appId}</span>
                      </th>
                      <td>
                        <span className={scopeTagClass(grant.scope)}>{SCOPE_LABELS[grant.scope]}</span>
                      </td>
                      <td>
                        <span className={grant.scope === "deploy_preview" && !revoked ? "cng-amber-txt" : undefined}>
                          {revoked ? "Revoked" : grant.expiresAt}
                        </span>
                      </td>
                      <td>
                        <button
                          type="button"
                          className="cng-btn cng-btn-danger"
                          disabled={disabled || revoked || !onRevokeGrant}
                          onClick={() => onRevokeGrant?.(grant)}
                        >
                          {revoked ? "Revoked" : "Revoke"}
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        ) : null}
      </div>

      {takeovers.map((takeover) => {
        const epochLabel = String(takeover.epoch);
        return (
          <div key={takeover.workspaceId} className="cng-card cng-card-surface">
            <div className="cng-line">
              <strong className="cng-lead">Live browser · Epoch {epochLabel}</strong>
              <span className="cng-tag">SecretGuard active</span>
            </div>
            <p className="cng-muted">
              SecretGuard active: session cookies, bearer tokens and .env values are redacted before stream frames
              render.
            </p>
            <div className="cng-grid2">
              <div className={takeover.active ? "cng-card" : "cng-card cng-card-surface"}>
                <div className="cng-line">
                  <strong>Agent driving</strong>
                  <span className="cng-tag cng-tag-muted">Epoch {epochLabel}</span>
                </div>
                <p className="cng-muted">
                  Workspace <span className="cng-mono">{takeover.workspaceId}</span>
                  {takeover.active ? " is paused while owner holds the takeover lease." : " is currently active."}
                </p>
                <div className="cng-actions">
                  <button
                    type="button"
                    className="cng-btn cng-btn-primary"
                    disabled={disabled || takeover.active || !onTakeControl}
                    onClick={() => onTakeControl?.(takeover.workspaceId)}
                  >
                    Take control
                  </button>
                </div>
              </div>

              <div className={takeover.active ? "cng-card cng-card-amber" : "cng-card"}>
                <div className="cng-line">
                  <strong>Owner in control</strong>
                  <span className={takeover.active ? "cng-tag cng-tag-amber" : "cng-tag cng-tag-muted"}>
                    {takeover.active ? `Epoch ${epochLabel} · Paused` : "Standby"}
                  </span>
                </div>
                <p className="cng-muted">
                  Agent browser actions are epoch-gated while you inspect or complete authentication.
                </p>
                <div className="cng-actions">
                  <button
                    type="button"
                    className="cng-btn"
                    disabled={disabled || !takeover.active || !onReleaseControl}
                    onClick={() => onReleaseControl?.(takeover.workspaceId)}
                  >
                    Release control
                  </button>
                </div>
              </div>
            </div>
          </div>
        );
      })}
    </section>
  );
}
