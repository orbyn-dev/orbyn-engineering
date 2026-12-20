import { useEffect, useRef, useState } from "react";
import { canSendPersonKey } from "../../../api/personKey";
import type { Project } from "../../../api/types";
import type { RepositoryForgeAccess } from "../../../generated/RepositoryForgeAccess";
import { AWAKE, topics } from "../../../lib/dataRefresh";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { NativeButton, NativeSelect } from "../../../ui/native";
import { reposApi } from "../../repos";
import { checkRepositoryAccess, setRepositoryForge } from "../api";
import { settingsLabel } from "../settingsSearch";
import "./repositoryAccess.css";

type Folder = Pick<Project, "id" | "name" | "trusted" | "is_git">;
type Props = {
  project?: Folder;
  projects?: Folder[];
  onSelectProject?(id: string): void;
  offline: boolean;
  scanning: boolean;
  forgejoOff?: boolean;
};

/** Host sign-in is machine-wide. This check belongs to the selected project/checkout. */
export function RepositoryAccess({ project, projects, onSelectProject, offline, scanning, forgejoOff = false }: Props) {
  if (!project) return null;
  const title = settingsLabel("source-control-repository-access");
  return (
    <section aria-label={title}>
      <div className="set-hosts-head"><b>{title}</b></div>
      <div className="set-repo-access">
        {projects && projects.length > 1 && onSelectProject ? (
          <div>
            <label>Project
              <NativeSelect
                ariaLabel="Project"
                value={project.id}
                options={projects.map((item) => ({ value: item.id, label: item.name }))}
                onChange={onSelectProject}
              />
            </label>
          </div>
        ) : null}
        {!canSendPersonKey() ? <div>Open the desktop app to check repository access.</div>
          : offline ? <div>Reconnect to check repository access.</div>
          : !project.trusted ? <div>Trust this project before checking repository access.</div>
          : scanning ? <div role="status">Checking source control…</div>
          : <RepositoryPicker key={project.id} project={project} forgejoOff={forgejoOff} />}
      </div>
    </section>
  );
}

function RepositoryPicker({ project, forgejoOff }: { project: Folder; forgejoOff: boolean }) {
  const repos = useAsync(`settings-repositories:${project.id}`, (signal) => reposApi().list(project.id, signal),
    { refreshOn: topics(AWAKE, "projects") });
  if (repos.status === "loading") return <div role="status">Loading repositories…</div>;
  if (repos.status === "error") return (
    <div><span role="alert">{repos.error.message}</span><NativeButton size="sm" onClick={repos.reload}>Retry</NativeButton></div>
  );
  const folders = repos.data?.repositories.length ? repos.data.repositories : [project];
  // A folder can disappear, move or lose trust while Settings is open. Invalidate the
  // checked origin before offering any action for the replacement list.
  const identity = JSON.stringify([forgejoOff, folders.map((folder) => [folder.id, folder.trusted, folder.is_git, "path" in folder && folder.path])]);
  return <AccessCheck key={identity} projectId={project.id} folders={folders} forgejoOff={forgejoOff} />;
}

function accountLine(result: RepositoryForgeAccess) {
  if (result.can_map && result.mapping === "auto" && result.forge === "github") return "Automatic detection";
  const host = ({ azure: "Azure DevOps", forgejo: "Forgejo", github: "GitHub", gitlab: "GitLab", bitbucket: "Bitbucket" } as Record<string, string>)[result.forge];
  return [host ?? result.forge, result.account ?? "Account unavailable"].join(" · ");
}

function AccessCheck({ projectId, folders, forgejoOff }: {
  projectId: string; folders: Folder[]; forgejoOff: boolean;
}) {
  const [selected, setSelected] = useState(projectId);
  const repo = folders.find((item) => item.id === selected) ?? folders[0]!;
  const [result, setResult] = useState<RepositoryForgeAccess | null>(null);
  const [busy, setBusy] = useState<"checking" | "saving" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const read = useRef<AbortController | null>(null);
  const check = useRef<HTMLButtonElement>(null);
  useEffect(() => () => read.current?.abort(), []);
  const blocked = !repo.trusted ? "Trust this repository before checking access."
    : !repo.is_git ? "Set up Git in this folder before checking access." : null;

  function pick(id: string) {
    read.current?.abort();
    setSelected(id);
    setResult(null);
    setError(null);
    setBusy(null);
  }

  async function run(previous?: RepositoryForgeAccess) {
    if (busy || blocked || (previous?.mapping === "auto" && forgejoOff)) return;
    setBusy(previous ? "saving" : "checking");
    setError(null);
    if (!previous) setResult(null);
    const controller = new AbortController();
    read.current = controller;
    try {
      const answer = previous
        ? await setRepositoryForge(projectId, repo.id, {
          mapping: previous.mapping === "forgejo" ? "auto" : "forgejo",
          origin_id: previous.origin_id,
        })
        : await checkRepositoryAccess(projectId, repo.id, controller.signal);
      if (!controller.signal.aborted) setResult(answer);
    } catch (cause) {
      if (controller.signal.aborted) return;
      const failure = toFailure(cause);
      setResult(null);
      setError(failure.code === "settings_conflict" ? "The origin changed. Check access again." : failure.message);
      if (previous) check.current?.focus();
    } finally {
      if (!controller.signal.aborted) setBusy(null);
    }
  }

  return (
    <>
      <div>
        {folders.length === 1 ? <span>{repo.name}</span> :
          <label>Repository
            <NativeSelect
              ariaLabel="Repository"
              value={repo.id}
              disabled={busy === "saving"}
              options={folders.map((folder) => ({ value: folder.id, label: folder.name }))}
              onChange={pick}
            />
          </label>}
        <NativeButton size="sm" ref={check} disabled={!!blocked} aria-disabled={!!busy} onClick={() => void run()}>Check access</NativeButton>
      </div>
      {blocked || error ? <div role={error ? "alert" : "status"}>{blocked ?? error}</div> : null}
      {busy || result ? <div role="status">
        {busy ? (busy === "saving" ? "Saving…" : "Checking access…") : result ? (
          <div className="set-repo-result">
            <strong>{accountLine(result)}</strong>
            <span>{result.host}/{result.repository}</span>
            {result.problem ?? (result.readable ? "Read access verified" : "Couldn’t verify read access.")}
          </div>
        ) : null}
      </div> : null}
      {result?.can_map ? <div>
        <div>Host for this origin<span>{result.mapping === "forgejo" ? "Forgejo" : "Automatic"} · This machine only</span></div>
        <NativeButton size="sm" disabled={forgejoOff && result.mapping === "auto"} aria-disabled={!!busy} onClick={() => void run(result)}>
          {result.mapping === "forgejo" ? "Use automatic detection" : "Use Forgejo"}
        </NativeButton>
      </div> : null}
    </>
  );
}
