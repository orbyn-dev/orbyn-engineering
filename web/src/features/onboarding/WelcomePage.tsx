import { Download, Folder, Plus, RefreshCw, TriangleAlert } from "lucide-react";
import { useState } from "react";
import type { EngineStatus } from "../../api/types";
import { relativeTime } from "../../lib/format";
import { toFailure } from "../../lib/useAsync";
import { navigate, routeHref } from "../../product/state/route";
import { reopenWelcome } from "../../product/state/welcomeSteps";
import { useUi } from "../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { NotVerifiedLabel, useNotVerified } from "../../product/engines/notVerified";
import { UnmanagedLabel } from "../../product/engines/UnmanagedLabel";
import { ProviderLogo } from "../../product/ui/ProviderLogo";
import { ErrorState } from "../../product/ui/states";
import { ProjectBadge } from "../../product/ui/badges";
import { NativeButton, StatusPill } from "../../ui/native";
import { AppDataNoticePanel } from "../../product/dataNotice/AppDataNotice";
import { useTrackers, WelcomeTrackers } from "../issues";
import { SkillsNotice } from "./SkillsNotice";
import { useDefaultEngine } from "./useDefaultEngine";
import { agentRow, listedAgents, noEngineReady, recentProjects, type AgentRow } from "./welcomeModel";
import "./onboarding.css";

function AgentRowView({ row, chosen, canChoose, notVerified, onUse }: { row: AgentRow; chosen: boolean; canChoose: boolean; notVerified: boolean; onUse(engine: EngineStatus): Promise<void> }) {
  const [busy, setBusy] = useState(false);
  const pushToast = useUi((state) => state.pushToast);
  const { engine } = row;
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(engine.sign_in_command ?? "");
      pushToast(`Copied the ${engine.name} sign-in command. Run it in a terminal.`);
    } catch {
      pushToast("Couldn't copy the command.");
    }
  };
  return (
    <li className="welcome-agent-row">
      <span className="welcome-avatar" aria-hidden><ProviderLogo engine={engine} size={16} decorative /></span>
      <span className="welcome-agent-name">
        <b>{engine.name}</b>
        <small>{row.detail}</small>
      </span>
      <span className="welcome-agent-status">
        <span className="welcome-agent-state" data-state={row.state}>{row.status}</span>
        {/* Installed ACP engines only; the pills never replace the status word or the button, and no data draws no pill. */}
        {engine.tier === "acp" && engine.installed ? (
          <>
            <UnmanagedLabel engine={engine} />
            <NotVerifiedLabel show={notVerified} />
          </>
        ) : null}
      </span>
      <span className="welcome-agent-act">
        {row.state === "ready" ? (
          chosen ? (
            <StatusPill tone="done" label="Used for new threads" />
          ) : (
            <NativeButton size="sm" disabled={!canChoose || busy} busy={busy} onClick={() => { setBusy(true); void onUse(engine).finally(() => setBusy(false)); }}>
              Use for new threads
            </NativeButton>
          )
        ) : row.state === "signin" ? (
          engine.sign_in_command ? <NativeButton size="sm" onClick={() => void copy()}>Sign in</NativeButton> : <a className="native-btn native-btn-secondary native-btn-sm" href={routeHref({ name: "settings", section: "providers" })}>Sign in</a>
        ) : (
          <a className="native-btn native-btn-secondary native-btn-sm" href={routeHref({ name: "settings", section: "providers" })}>How to install</a>
        )}
      </span>
    </li>
  );
}

/**
 * The Welcome page: what a person sees first. Open or clone a project, connect a tracker, pick the engine new threads
 * start with, and go back to a recent project. Names, paths and engine text are drawn as text. Each button is one click, one action.
 */
export function WelcomePage() {
  const setPalette = useUi((state) => state.setPalette);
  const pushToast = useUi((state) => state.pushToast);
  const engines = useWorkspace((state) => state.engines.data);
  const refresh = useWorkspace((state) => state.refreshEngines);
  const projects = useVisibleProjects();
  const agentError = useWorkspace((state) => state.engines.error);
  const projectError = useWorkspace((state) => state.projects.error);
  const threads = useWorkspace((state) => state.threads);
  const trackers = useTrackers();
  const defaults = useDefaultEngine();
  const [notice, setNotice] = useState(false);
  const rows = listedAgents(engines ?? []).map(agentRow);
  const notVerified = useNotVerified(rows.map((row) => row.engine));
  const recent = recentProjects(projects ?? [], threads);
  const use = async (engine: EngineStatus) => {
    try {
      await defaults.choose(engine.id);
      pushToast(`New threads start on ${engine.name}.`);
    } catch (failure) {
      // The hook rethrows the service's words as a plain Error, so its message is the reason.
      pushToast(`Couldn't change the engine. ${failure instanceof Error ? failure.message : toFailure(failure).message}`);
    }
  };
  const open = (id: string, trusted: boolean) => navigate(trusted ? { name: "new", projectId: id } : { name: "trust", projectId: id, threadId: null });
  return (
    <div className="welcome-page" data-trackers={trackers.rows !== null || undefined}>
      <header>
        <h1 tabIndex={-1} data-page-title>Welcome to Orbyn Engineering</h1>
        <p>Open a project{trackers.rows !== null ? ", connect a tracker" : ""} and pick the engine your threads start with.</p>
        <div className="welcome-project-actions">
          <NativeButton size="sm" onClick={() => reopenWelcome(0)}>Guided setup</NativeButton>
          <NativeButton
            size="sm"
            variant="ghost"
            aria-expanded={notice}
            aria-label={notice ? "Hide the app data notice" : "Read the app data notice"}
            onClick={() => setNotice(!notice)}
          >
            {notice ? "Hide" : "Read the app data notice"}
          </NativeButton>
        </div>
      </header>
      <SkillsNotice />
      {notice ? <AppDataNoticePanel /> : null}
      <section aria-labelledby="welcome-projects">
        <h2 id="welcome-projects">Projects</h2>
        <div className="welcome-project-actions">
          <NativeButton size="sm" icon={<Plus size={13} strokeWidth={1.5} aria-hidden />} onClick={() => setPalette("add-project-new")}>New project</NativeButton>
          <NativeButton size="sm" icon={<Download size={13} strokeWidth={1.5} aria-hidden />} onClick={() => setPalette("add-project-url")}>Clone a repository</NativeButton>
          <NativeButton variant="primary" size="sm" icon={<Folder size={13} strokeWidth={1.5} aria-hidden />} onClick={() => setPalette("add-project")}>Add a folder</NativeButton>
        </div>
        <h3 className="welcome-subhead">Recent projects</h3>
        {projectError ? <ErrorState compact title="Couldn’t load recent projects" failure={projectError}
          onRetry={() => void useWorkspace.getState().refreshProjects()} /> : projects === null ? (
          <p className="welcome-quiet" role="status">Reading projects…</p>
        ) : recent.length === 0 ? (
          <p className="welcome-quiet">Projects you open or clone show up here.</p>
        ) : (
          <ul className="welcome-project-list">
            {recent.map(({ project, lastAt, threads: count }) => (
              <li key={project.id}>
                <div className="welcome-project-row" role="link" tabIndex={0} onClick={() => open(project.id, project.trusted)} onKeyDown={(event) => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); open(project.id, project.trusted); } }}>
                  <ProjectBadge name={project.name} project={project} />
                  <span className="welcome-project-name">
                    <b>{project.name}</b>
                    <span className="mono" title={project.path}>{project.path}</span>
                  </span>
                  <span className="welcome-quiet">{relativeTime(lastAt)}</span>
                  <span className="welcome-quiet">{count} {count === 1 ? "thread" : "threads"}</span>
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>
      {!agentError && noEngineReady(engines) ? (
        <div className="welcome-banner" role="status">
          <TriangleAlert size={15} strokeWidth={1.5} aria-hidden />
          <span>No engine is ready. Sign in to one below, or install Claude Code, Codex or OpenCode.</span>
          <NativeButton size="sm" icon={<RefreshCw size={13} strokeWidth={1.5} aria-hidden />} onClick={() => void refresh()}>Check again</NativeButton>
        </div>
      ) : null}
      <section aria-labelledby="welcome-agents">
        <h2 id="welcome-agents">Agents</h2>
        {agentError ? <ErrorState compact title="Couldn’t check agents" failure={agentError} onRetry={() => void refresh()} /> : engines === null ? (
          <p className="welcome-quiet" role="status">Looking for agents…</p>
        ) : (
          <ul className="welcome-agent-list" aria-label="Agents on this computer">
            {rows.map((row) => (
              <AgentRowView key={row.engine.id} row={row} chosen={defaults.engine === row.engine.id} canChoose={defaults.loaded} notVerified={notVerified.has(row.engine.id)} onUse={use} />
            ))}
          </ul>
        )}
      </section>
      <WelcomeTrackers />
    </div>
  );
}
