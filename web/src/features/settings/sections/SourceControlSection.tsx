import { CloudOff, RefreshCw } from "lucide-react";
import { settingsLabel } from "../settingsSearch";
import { useMemo, useRef, useState } from "react";
import { useConnection } from "../../../product/state/connection";
import { listForges } from "../api";
import { useAsync } from "../../../lib/useAsync";
import { NativeButton, ToggleSwitch } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { Empty, ErrorState, Loading } from "../../../product/ui/states";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { IssueTrackersSettings } from "../../issues";
import { useWorkspace } from "../../../product/state/workspace";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { SourceControlWriting } from "./SourceControlWriting";
import { extractGitHubHostAccounts, ForgeIdentityRules } from "./forge-identity/ForgeIdentityRules";
import { RepositoryAccess } from "./RepositoryAccess";
import { HostRow } from "./HostRow";
import { useHostSwitch } from "./useHostSwitch";

/** Resolves the project for tracker bindings and repository access, keeping multi-project workspaces reachable in All projects scope. */
function useSourceControlProjects(pickedProjectId: string | null) {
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
    // A single-project workspace has one possible target, so its bindings stay put while the catalog loads or fails.
    const sole = catalogUnavailable && visibleProjects.length === 1 ? visibleProjects[0] : undefined;
    return { projectId: sole?.id ?? null, current: sole, pickerProjects: undefined };
  }
  if (selection?.kind === "checkout") {
    return {
      projectId: selection.project_id,
      current: visibleProjects.find((project) => project.id === selection.project_id),
      pickerProjects: undefined,
    };
  }
  if (selection?.kind === "project_group" && selection.project_ids.length === 1) {
    const id = selection.project_ids[0]!;
    return {
      projectId: id,
      current: visibleProjects.find((project) => project.id === id),
      pickerProjects: undefined,
    };
  }
  const candidates = selection?.kind === "project_group"
    ? visibleProjects.filter((project) => selection.project_ids.includes(project.id))
    : visibleProjects;
  const selected = candidates.find((project) => project.id === pickedProjectId)
    ?? candidates.find((project) => project.trusted && project.is_git)
    ?? candidates[0];
  return {
    projectId: selected?.id ?? null,
    current: selected,
    pickerProjects: candidates.length > 1 ? candidates : undefined,
  };
}

export function SourceControlSection() {
  const [pickedProjectId, setPickedProjectId] = useState<string | null>(null);
  const [rulesVersion, setRulesVersion] = useState(0);
  const bumpRules = () => setRulesVersion((v) => v + 1);
  const { projectId, current, pickerProjects } = useSourceControlProjects(pickedProjectId);
  const forges = useAsync("forges", (signal) => listForges(signal));
  const offline = useConnection((state) => state.offline);
  const hosts = useHostSwitch(forges.reload);
  const scannedAt = useRef<number | null>(null);
  if (forges.status === "ready" && !offline) scannedAt.current = Date.now();
  return (
    <>
      <SourceControlWriting />
      {/* Older services reject the entire query when attribution is unknown. Keep its read and retry independent. */}
      <PreferenceGroups groups={[{ title: "", rows: [
        {
          key: "orbyn_coauthor_attribution",
          title: settingsLabel("source-control-coauthor-attribution"),
          description: "Include Orbyn Engineering co-author attribution in commits, pull requests, and issues",
          render: (value, _save, control) => {
            if (control.all) {
              return control.mixed ? (
                <button
                  type="button"
                  role="switch"
                  aria-label="Co-authored attribution"
                  aria-checked="mixed"
                  disabled={control.disabled}
                  className="native-toggle-track"
                  data-checked="mixed"
                  onClick={() => void control.commit({ op: "set", value: true })}
                >
                  <span className="native-toggle-thumb" aria-hidden="true" />
                </button>
              ) : (
                <ToggleSwitch
                  checked={value === true}
                  disabled={control.disabled}
                  onChange={(checked) => void control.commit({ op: "set", value: checked })}
                  label="Co-authored attribution"
                  className="setting-toggle-bare"
                />
              );
            }
            const selected = !control.hasOverride
              ? "default"
              : control.mixed
                ? ""
                : value === true
                  ? "on"
                  : "off";
            return (
              <Segmented<"default" | "on" | "off">
                label="Co-authored attribution"
                value={selected as "default" | "on" | "off"}
                options={[
                  { value: "default", label: "Default", disabled: control.disabled },
                  { value: "on", label: "On", disabled: control.disabled },
                  { value: "off", label: "Off", disabled: control.disabled },
                ]}
                onChange={(next) => {
                  if (next === "default") void control.commit({ op: "inherit" });
                  else void control.commit({ op: "set", value: next === "on" });
                }}
              />
            );
          },
        },
      ] }]} />
      <PreferenceGroups groups={[{ title: "", rows: [
        {
          key: "auto_pull", title: settingsLabel("source-control-automatic-pull"),
          description: "Keep tracked branches up to date in the background",
        },
      ] }]} />
      <IssueTrackersSettings projectId={projectId} projectName={pickerProjects ? current?.name : undefined} />
      <div className="set-hosts-head">
        <b>Hosts</b>
        <NativeButton size="sm" disabled={offline} icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} onClick={forges.reload}>Rescan</NativeButton>
      </div>
      {hosts.failed ? <p className="banner" role="alert">Couldn’t change that host. {hosts.failed}</p> : null}
      {offline ? <p className="banner" role="status"><CloudOff size={14} aria-hidden />You’re offline. Showing the last scan{scannedAt.current ? ` from ${new Date(scannedAt.current).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false })}` : ""}. Rescan and sign-in are unavailable.</p> : null}
      {forges.status === "loading" ? (
        <><span className="sr-only" role="status">Rescanning your remotes…</span><Loading label="Checking source control" rows={3} /></>
      ) : forges.status === "error" ? (
        <ErrorState title="Couldn't check source control" failure={forges.error} onRetry={forges.reload} />
      ) : forges.data.length === 0 ? (
        <Empty title="No Git hosts found"><p>Add a project with a remote and they appear here.</p>
          <NativeButton size="sm" disabled={offline} icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} onClick={forges.reload}>Rescan</NativeButton></Empty>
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
        project={current}
        projects={pickerProjects}
        onSelectProject={setPickedProjectId}
        offline={offline}
        forgejoOff={hosts.off.includes("forgejo") || forges.data?.some((host) => host.id === "forgejo" && host.enabled === false)}
        forgeAccounts={forges.status === "ready" ? extractGitHubHostAccounts(forges.data) : undefined}
        rulesVersion={rulesVersion}
        onRulesChanged={bumpRules}
        scanning={forges.refreshing || hosts.busy !== null}
      />
    </>
  );
}
