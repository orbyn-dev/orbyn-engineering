import { Download, Folder, Plus, RefreshCw, TriangleAlert } from "lucide-react";
import { useState } from "react";
import type { EngineStatus } from "../../api/types";
import { relativeTime } from "../../lib/format";
import { toFailure } from "../../lib/useAsync";
import { routeHref } from "../../product/state/route";
import { reopenWelcome } from "../../product/state/welcomeSteps";
import { useUi } from "../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { isOrbynHarnessEngine } from "../../product/engines/harnessModel";
import { UnmanagedLabel } from "../../product/engines/UnmanagedLabel";
import { ProviderLogo } from "../../product/ui/ProviderLogo";
import { ErrorState } from "../../product/ui/states";
import { ProjectBadge } from "../../product/ui/badges";
import { NativeButton, StatusPill } from "../../ui/native";
import { useTrackers, WelcomeTrackers } from "../issues";
import { SkillsNotice } from "./SkillsNotice";
import { useDefaultEngine } from "./useDefaultEngine";
import { agentRow, listedAgents, noEngineReady, recentProjects, type AgentRow } from "./welcomeModel";
import "./onboarding.css";

function AgentRowView({ row, chosen, canChoose, onUse }: { row: AgentRow; chosen: boolean; canChoose: boolean; onUse(engine: EngineStatus): Promise<void> }) {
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
        {/* Installed ACP engines only; the pill never replaces the status word or the button, and no data draws no pill. */}
        {engine.tier === "acp" && engine.installed ? <UnmanagedLabel engine={engine} /> : null}
      </span>
      <span className="welcome-agent-act">
        {row.state === "ready" ? (
          chosen ? (
            <StatusPill tone="done" label="Used for new threads" />
          ) : (
            <NativeButton size="sm" disabled={!canChoose || busy} busy={busy} aria-label={`Use for new threads: ${engine.name}`} onClick={() => { setBusy(true); void onUse(engine).finally(() => setBusy(false)); }}>
              Use for new threads
            </NativeButton>
          )
        ) : row.state === "signin" ? (
          isOrbynHarnessEngine(engine.id) ? (
            <a className="native-btn native-btn-secondary native-btn-sm" href={routeHref({ name: "settings", section: "harness" })} aria-label={`Set up API key for ${engine.name}`}>Set up API key</a>
          ) : engine.sign_in_command ? (
            <NativeButton size="sm" aria-label={`Sign in to ${engine.name}`} onClick={() => void copy()}>Sign in</NativeButton>
          ) : (
            <a className="native-btn native-btn-secondary native-btn-sm" href={routeHref({ name: "settings", section: "providers" })} aria-label={`Sign in to ${engine.name}`}>Sign in</a>
          )
        ) : row.state === "update" ? (
          <a className="native-btn native-btn-secondary native-btn-sm" href={routeHref({ name: "settings", section: "providers" })} aria-label={`${row.status === "Needs update" ? "Update" : "Review"} ${engine.name}`}>
            {row.status === "Needs update" ? "Update" : "Review"}
          </a>
        ) : (
          <a className="native-btn native-btn-secondary native-btn-sm" href={routeHref({ name: "settings", section: "providers" })} aria-label={`How to install ${engine.name}`}>How to install</a>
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
  const rows = listedAgents(engines ?? []).map(agentRow);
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
  return (
    <div className="welcome-page" data-trackers={trackers.rows !== null || undefined}>
      <header>
        <h1 tabIndex={-1} data-page-title>Welcome to Orbyn Engineering</h1>
        <p>Open a project{trackers.rows !== null ? ", connect a tracker" : ""} and pick the engine your threads start with.</p>
        <div className="welcome-project-actions">
          <NativeButton size="sm" onClick={() => reopenWelcome(0)}>Guided setup</NativeButton>
        </div>
      </header>
      <SkillsNotice />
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
                <a
                  className="welcome-project-row"
                  href={routeHref(project.trusted ? { name: "new", projectId: project.id } : { name: "trust", projectId: project.id, threadId: null })}
                >
                  <ProjectBadge name={project.name} project={project} />
                  <span className="welcome-project-name">
                    <b>{project.name}</b>
                    <span className="mono" title={project.path}>{project.path}</span>
                  </span>
                  <span className="welcome-quiet">{relativeTime(lastAt)}</span>
                  <span className="welcome-quiet">{count} {count === 1 ? "thread" : "threads"}</span>
                </a>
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
          <>
            {defaults.error ? <ErrorState compact title="Couldn’t load default engine" failure={defaults.error} onRetry={defaults.retry} /> : null}
            <ul className="welcome-agent-list" aria-label="Agents on this computer">
              {rows.map((row) => (
                <AgentRowView key={row.engine.id} row={row} chosen={defaults.engine === row.engine.id} canChoose={defaults.loaded} onUse={use} />
              ))}
            </ul>
          </>
        )}
      </section>
      <WelcomeTrackers />
    </div>
  );
}
