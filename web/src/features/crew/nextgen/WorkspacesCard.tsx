import { useState, type FormEvent, type JSX } from "react";
import type { BrowserTakeoverStatus } from "../../../generated/BrowserTakeoverStatus";
import type { CreateRoleGrantRequest } from "../../../generated/CreateRoleGrantRequest";
import type { CrewRoleGrant } from "../../../generated/CrewRoleGrant";
import type { CrewRoleWorkspace } from "../../../generated/CrewRoleWorkspace";
import type { CrewWorkspacesState } from "../../../generated/CrewWorkspacesState";
import type { RoleGrantScope } from "../../../generated/RoleGrantScope";
import type { WorkspaceRole } from "../../../generated/WorkspaceRole";
import { TimeMachinePanel } from "./futures";
import { formatLocaleTimestamp } from "./ReturnBriefingCard";
import "./nextgen.css";

export interface WorkspacesCardProps {
  state: CrewWorkspacesState;
  onRevokeGrant?: (grant: CrewRoleGrant) => void;
  onCreateGrant?: (request: CreateRoleGrantRequest) => unknown | Promise<unknown>;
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

const ROLES: WorkspaceRole[] = ["frontend", "backend", "designer", "qa", "reviewer", "delivery"];
const SCOPES: RoleGrantScope[] = ["read", "write", "deploy_preview"];
const EXPIRY_OPTIONS = [
  { label: "5 minutes", value: 300 },
  { label: "15 minutes", value: 900 },
  { label: "1 hour", value: 3600 },
  { label: "24 hours", value: 86400 },
];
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
  onCreateGrant,
  onTakeControl,
  onReleaseControl,
  onTeardownWorkspace,
  disabled = false,
}: WorkspacesCardProps): JSX.Element {
  const [grantRole, setGrantRole] = useState<WorkspaceRole>("delivery");
  const [appId, setAppId] = useState("");
  const [grantScope, setGrantScope] = useState<RoleGrantScope>("read");
  const [ttlSecs, setTtlSecs] = useState(300);
  const activeWorkspaces = state.workspaces.filter((ws) => ws.status !== "torn_down");
  const activeGrants = state.grants.filter((grant) => !grant.revokedAt);
  const takeovers: BrowserTakeoverStatus[] = state.takeovers;
  const submitGrant = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const trimmed = appId.trim();
    if (!trimmed || !onCreateGrant) return;
    const request = { role: grantRole, appId: trimmed, scope: grantScope, ttlSecs: BigInt(ttlSecs) };
    void Promise.resolve(onCreateGrant(request)).then((ok) => {
      if (ok !== false) setAppId("");
    }, () => undefined);
  };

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
                      aria-label={`Teardown ${ROLE_LABELS[ws.role]} workspace ${formatWorkspaceLocation(ws)}`}
                      disabled={disabled}
                      onClick={() => onTeardownWorkspace(ws)}
                    >
                      Teardown
                    </button>
                  ) : null}
                </div>
                <span className="cng-mono">{formatWorkspaceLocation(ws)}</span>
                <span className={ws.status === "paused_for_takeover" ? "cng-tag cng-tag-amber" : "cng-tag cng-tag-muted"}>
                  {ws.status === "paused_for_takeover" ? "Paused for takeover" : "Active"}
                </span>
              </div>
            ))}
          </div>
        ) : (
          <p className="cng-muted">No active role workspaces.</p>
        )}
        {onCreateGrant ? (
          <form className="cng-stack" aria-label="Create role grant" onSubmit={submitGrant}>
            <strong className="cng-lead">Create expiring grant</strong>
            <div className="cng-grid2">
              <label className="cng-opt">
                <span className="cng-opt-head">Role</span>
                <select
                  className="cng-input"
                  value={grantRole}
                  disabled={disabled}
                  onChange={(event) => setGrantRole(event.target.value as WorkspaceRole)}
                >
                  {ROLES.map((role) => (
                    <option key={role} value={role}>{ROLE_LABELS[role]}</option>
                  ))}
                </select>
              </label>
              <label className="cng-opt">
                <span className="cng-opt-head">Scope</span>
                <select
                  className="cng-input"
                  value={grantScope}
                  disabled={disabled}
                  onChange={(event) => setGrantScope(event.target.value as RoleGrantScope)}
                >
                  {SCOPES.map((scope) => (
                    <option key={scope} value={scope}>{SCOPE_LABELS[scope]}</option>
                  ))}
                </select>
              </label>
              <label className="cng-opt">
                <span className="cng-opt-head">App id</span>
                <input
                  className="cng-input"
                  value={appId}
                  disabled={disabled}
                  placeholder="github"
                  onChange={(event) => setAppId(event.target.value)}
                />
              </label>
              <label className="cng-opt">
                <span className="cng-opt-head">Expiry TTL</span>
                <select
                  className="cng-input"
                  value={ttlSecs}
                  disabled={disabled}
                  onChange={(event) => setTtlSecs(Number(event.target.value))}
                >
                  {EXPIRY_OPTIONS.map((option) => (
                    <option key={option.value} value={option.value}>{option.label}</option>
                  ))}
                </select>
              </label>
            </div>
            <div className="cng-actions">
              <button
                type="submit"
                className="cng-btn cng-btn-primary"
                disabled={disabled || !appId.trim()}
              >
                Create grant
              </button>
            </div>
          </form>
        ) : null}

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
                          {revoked ? "Revoked" : formatLocaleTimestamp(grant.expiresAt)}
                        </span>
                      </td>
                      <td>
                        <button
                          type="button"
                          className="cng-btn cng-btn-danger"
                          aria-label={`${revoked ? "Revoked" : "Revoke"} ${ROLE_LABELS[grant.role]} ${grant.appId} grant`}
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
              <strong className="cng-lead">Browser control · Epoch {epochLabel}</strong>
              {takeover.secretInDom && <span className="cng-tag cng-tag-amber">SecretGuard active</span>}
            </div>
            <p className="cng-muted">
              Only the recorded control state appears here. No browser frames are displayed.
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
                    aria-label={`Take control: ${takeover.workspaceId}`}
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
                  A control lease expires when the viewer stops responding.
                </p>
                <div className="cng-actions">
                  <button
                    type="button"
                    className="cng-btn"
                    aria-label={`Release control: ${takeover.workspaceId}`}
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

      <TimeMachinePanel projectId={state.projectId} disabled={disabled} />
    </section>
  );
}
