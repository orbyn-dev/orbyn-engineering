import { CloudOff, RefreshCw } from "lucide-react";
import { useMemo, useState } from "react";
import { useAsync } from "../../../../lib/useAsync";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { NativeButton } from "../../../../ui/native";
import { IssueTrackersSettings, useTrackers } from "../../../issues";
import { listForges } from "../../api";
import { useSettingsScope } from "../../rows/SettingsScopeContext";
import { extractGitHubHostAccounts, ForgeIdentityRules } from "../forge-identity/ForgeIdentityRules";
import { HostRow } from "../HostRow";
import { RepositoryAccess } from "../RepositoryAccess";
import { useHostSwitch } from "../useHostSwitch";

/**
 * Resolves the scoped project cleanly from `ScopeSentence`.
 * - `scopedProject`: the unambiguous project selected in `ScopeSentence` (or sole project), used by IssueTrackersSettings
 *   without ever being mutated by RepositoryAccess.
 * - `repoProject` / `repoPickerProjects`: used by RepositoryAccess; when a project is selected in ScopeSentence,
 *   no second Project dropdown is shown.
 */
function useForgeProjects(pickedRepoProjectId: string | null) {
  const scope = useSettingsScope();
  const selection = scope?.catalog?.selection;
  const rawProjects = useWorkspace((state) => state.projects.data);
  const libraryPath = useWorkspace((state) => state.managed.data?.library?.path);
  const visibleProjects = useMemo(
    () => (rawProjects ?? []).filter((project) => !project.library && !project.scratch && (!libraryPath || project.path !== libraryPath)),
    [rawProjects, libraryPath],
  );
  const catalogUnavailable = Boolean(scope?.active && (scope.error || !scope.catalog));
  if (catalogUnavailable || (scope?.active && selection?.kind === "unavailable")) {
    const sole = catalogUnavailable && visibleProjects.length === 1 ? visibleProjects[0] : undefined;
    return { scopedProject: sole, repoProject: sole, repoPickerProjects: undefined };
  }
  if (selection?.kind === "checkout") {
    const matched = visibleProjects.find((project) => project.id === selection.project_id);
    return { scopedProject: matched, repoProject: matched, repoPickerProjects: undefined };
  }
  if (selection?.kind === "project_group" && selection.project_ids.length === 1) {
    const id = selection.project_ids[0]!;
    const matched = visibleProjects.find((project) => project.id === id);
    return { scopedProject: matched, repoProject: matched, repoPickerProjects: undefined };
  }
  const candidates = selection?.kind === "project_group"
    ? visibleProjects.filter((project) => selection.project_ids.includes(project.id))
    : visibleProjects;
  const sole = candidates.length === 1 ? candidates[0] : undefined;
  if (sole) {
    return { scopedProject: sole, repoProject: sole, repoPickerProjects: undefined };
  }
  const selectedForAccess = candidates.find((project) => project.id === pickedRepoProjectId)
    ?? candidates.find((project) => project.trusted && project.is_git)
    ?? candidates[0];
  return {
    scopedProject: undefined,
    repoProject: selectedForAccess,
    repoPickerProjects: candidates.length > 1 ? candidates : undefined,
  };
}

export function ForgesTab() {
  const [pickedRepoProjectId, setPickedRepoProjectId] = useState<string | null>(null);
  const [rulesVersion, setRulesVersion] = useState(0);
  const bumpRules = () => setRulesVersion((v) => v + 1);
  const { scopedProject, repoProject, repoPickerProjects } = useForgeProjects(pickedRepoProjectId);
  const trackers = useTrackers();
  const [scannedAt, setScannedAt] = useState<number | null>(null);
  const forges = useAsync("forges", async (signal) => {
    const result = await listForges(signal);
    if (!signal.aborted) setScannedAt(Date.now());
    return result;
  });
  const offline = useConnection((state) => state.offline);
  const hosts = useHostSwitch(forges.reload);

  return (
    <>
      <div className="set-hosts-head">
        <div className="sc-device-head">
          <b>Forge hosts on this device</b>
          <span className="setting-line-desc">CLI sign-ins and host toggles apply across all projects on this device.</span>
        </div>
        <NativeButton size="sm" disabled={offline} icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} onClick={forges.reload}>
          Rescan
        </NativeButton>
      </div>
      {hosts.failed ? <p className="banner" role="alert">Couldn’t change that host. {hosts.failed}</p> : null}
      {offline ? (
        <p className="banner" role="status">
          <CloudOff size={14} aria-hidden />
          You’re offline. Showing the last scan{scannedAt ? ` from ${new Date(scannedAt).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false })}` : ""}. Rescan and sign-in are unavailable.
        </p>
      ) : null}
      {forges.status === "loading" ? (
        <><span className="sr-only" role="status">Rescanning your remotes…</span><Loading label="Checking source control" rows={3} /></>
      ) : forges.status === "error" ? (
        <ErrorState title="Couldn't check source control" failure={forges.error} onRetry={forges.reload} />
      ) : forges.data.length === 0 ? (
        <Empty title="No Git hosts found">
          <p>Add a project with a remote and they appear here.</p>
          <NativeButton size="sm" disabled={offline} icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} onClick={forges.reload}>Rescan</NativeButton>
        </Empty>
      ) : (
        <div className="set-tbl set-hosts" role="table" aria-label="Hosts">
          {forges.data.map((forge) => (
            <HostRow
              key={forge.id}
              forge={forge}
              off={hosts.off.includes(forge.id) || forge.enabled === false}
              busy={hosts.busy === forge.id}
              offline={offline}
              onTurn={(on) => void hosts.turn(forge.id, on)}
              onRescan={forges.reload}
            />
          ))}
        </div>
      )}
      {forges.status === "ready" ? (
        <ForgeIdentityRules
          forges={forges.data}
          offline={offline}
          rulesVersion={rulesVersion}
          onRulesChanged={bumpRules}
        />
      ) : null}
      <RepositoryAccess
        project={repoProject}
        projects={repoPickerProjects}
        onSelectProject={setPickedRepoProjectId}
        offline={offline}
        forgejoOff={hosts.off.includes("forgejo") || forges.data?.some((host) => host.id === "forgejo" && host.enabled === false)}
        forgeAccounts={forges.status === "ready" ? extractGitHubHostAccounts(forges.data) : undefined}
        rulesVersion={rulesVersion}
        onRulesChanged={bumpRules}
        scanning={forges.refreshing || hosts.busy !== null}
      />
      {trackers.rows !== null ? <IssueTrackersSettings projectId={scopedProject?.id ?? null} />
        : trackers.status === "error" ? (
          <section id="source-control-issue-trackers" tabIndex={-1} aria-labelledby="trk-error-head">
            <div className="set-hosts-head"><b id="trk-error-head">Issue trackers</b></div>
            <ErrorState title="Couldn’t load issue trackers" failure={trackers.error!} onRetry={trackers.reload} />
          </section>
        ) : trackers.status === "ready" ? (
          <section id="source-control-issue-trackers" tabIndex={-1} aria-labelledby="trk-unavailable-head">
            <div className="set-hosts-head"><b id="trk-unavailable-head">Issue trackers</b></div>
            <p className="setting-line-desc">Issue trackers are not enabled on this service.</p>
          </section>
        ) : null}
    </>
  );
}
