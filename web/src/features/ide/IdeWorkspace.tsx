import { useEffect, useLayoutEffect, useMemo, useState } from "react";
import { FolderOpen, RotateCw } from "lucide-react";
import { api } from "../../api/client";
import { followVcsBranch } from "../../api/vcsBranch";
import type { Project } from "../../api/types";
import type { ExplorerWorktrees } from "../../generated/ExplorerWorktrees";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { Button, IconButton } from "../../ui/controls";
import { NativeSelect } from "../../ui/native";
import { reposApi, useRepos } from "../repos";
import { codeRoots } from "./api";
import { errorText, rootKey, sessionFor } from "./session/codeSession";
import { useIdeMode, type OpenCodeLocation } from "./ideModeStore";
import { RootPicker } from "./RootPicker";
import { linkJump, useLinkFocus } from "./useLinkFocus";
import { Workbench } from "./Workbench";
import "./ideWorkspace.css";

import { previousSelection, remember as persist, type Selection } from "./session/codeRecovery";
let remembered: Selection | null = previousSelection();
const folders = new Map<string, Selection>();

function normalized(path: string) { return path.replaceAll("\\", "/").replace(/\/+$/, ""); }
export function locate(rows: ExplorerWorktrees["worktrees"], request: OpenCodeLocation) {
  const file = normalized(request.path);
  const folder = request.worktreePath ? normalized(request.worktreePath) : "";
  const absolute = /^(?:[A-Za-z]:)?\//.test(file) ? file : folder ? folder + "/" + file : "";
  const row = request.worktreeId ? rows.find(item => item.id === request.worktreeId)
    : absolute ? [...rows].sort((a, b) => b.path.length - a.path.length)
      .find(item => absolute.startsWith(normalized(item.path) + "/"))
    : rows.find(item => item.is_main);
  if (!row) return null;
  const root = normalized(row.path) + "/";
  if (absolute && !absolute.startsWith(root)) return null;
  const path = absolute ? absolute.slice(root.length) : file;
  if (!path || path.split("/").includes("..")) return null;
  return { row, path };
}

export function IdeWorkspace() {
  const projects = useVisibleProjects();
  const request = useIdeMode(s => s.location);
  const [choice, setChoice] = useState<Selection | null>(() => remembered);
  const [picker, setPicker] = useState(false);
  useEffect(() => {
    const open = (event: KeyboardEvent) => {
      if (!event.isComposing && (event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "o" && !document.querySelector("dialog[open]")) {
        event.preventDefault();
        if (project) setPicker(true);
      }
    };
    window.addEventListener("keydown", open);
    return () => window.removeEventListener("keydown", open);
  });
  useEffect(() => {
    if (useWorkspace.getState().projects.data === null) void useWorkspace.getState().refreshProjects();
  }, []);
  const available = projects ?? [];
  const projectId = request?.project_id ?? choice?.project;
  const project = available.find(item => item.id === projectId);
  useLayoutEffect(() => {
    useIdeMode.setState({ projectName: project?.name ?? null });
    return () => useIdeMode.setState({ projectName: null });
  }, [project?.name]);
  function select(id: string) {
    useIdeMode.setState({ location: request && !request.project_id ? { ...request, project_id: id } : null });
    remembered = folders.get(id) ?? { project: id };
    setChoice(remembered);
    setPicker(false);
  }
  return <section className="code-workspace" aria-label="Code workspace" tabIndex={-1}>
    {project ? <ProjectRoot key={project.id} project={project} request={request}
      choice={choice?.project === project.id ? choice : { project: project.id }}
      remember={next => { remembered = next; persist("root", next); folders.set(next.project, next); setChoice(next); }}
      switchFolder={() => setPicker(true)} />
      : <>
        {projectId && projects && !project && <p role="alert">This folder is no longer available. Choose another folder.</p>}
        <RootPicker projects={available} select={select} />
      </>}
    {picker && <RootPicker projects={available} select={select} onClose={() => setPicker(false)} />}
  </section>;
}

function ProjectRoot({ project, choice, remember, switchFolder, request }: {
  project: Project;
  choice: Selection;
  remember(next: Selection): void;
  switchFolder(): void;
  request: OpenCodeLocation | null;
}) {
  const { view, reload } = useRepos(project.id);
  const repo = request ? request.repoId : choice.repo;
  const repos = view?.repositories ?? [];
  const selected = repos.find(row => row.id === repo);
  const trusted = project.trusted && selected?.trusted !== false;
  const [data, setData] = useState<{ repo?: string; rows: ExplorerWorktrees; refresh: number } | null>(null);
  const [message, setMessage] = useState("");
  const [refresh, setRefresh] = useState(0);
  const rows = data?.repo === repo ? data?.rows : undefined;
  const linkFocus = useLinkFocus(request);
  const located = rows && request ? locate(rows.worktrees, request) : null;
  const active = request ? located?.row : rows?.worktrees.find(row => choice.worktree ? row.id === choice.worktree : row.is_main);
  const revision = active?.checkout_revision;
  const noRevisions = active && active.read_only_reason !== "missing" &&
    rows?.worktrees.every(row => !row.checkout_revision);
  const stale = !request && !!choice.revision && choice.revision !== revision;
  const root = useMemo(() => active && revision
    ? { projectId: project.id, repoId: repo, worktreeId: active.id, revision }
    : null, [active, revision, project.id, repo]);
  useEffect(() => {
    if (!trusted) return;
    const ctrl = new AbortController();
    setMessage("");
    void codeRoots(project.id, repo, ctrl.signal).then(result => {
      if (!ctrl.signal.aborted) setData({ repo, rows: result, refresh });
    }).catch(error => {
      if (!ctrl.signal.aborted) { setMessage(errorText(error)); setData(null); }
    });
    return () => ctrl.abort();
  }, [project.id, repo, refresh, trusted]);
  // The branch stream addresses primary-repository worktrees by project and checkout.
  const watched = trusted && !stale && !repo && rows?.git && revision ? active?.id : undefined;
  useEffect(() => {
    if (!watched) return;
    return followVcsBranch([[project.id, watched]], (event) => {
      if (event.project_id !== project.id || event.worktree_id !== watched) return;
      setData(previous => {
        if (!previous || previous.repo) return previous;
        const row = previous.rows.worktrees.find(item => item.id === watched);
        if (!row || row.checkout_revision !== revision ||
          (row.branch === event.branch && row.head === event.head && row.detached === event.detached)) return previous;
        const worktrees = previous.rows.worktrees.map(item => item === row
          ? { ...item, branch: event.branch, head: event.head, detached: event.detached } : item);
        return { ...previous, rows: { ...previous.rows, worktrees } };
      });
    });
  }, [project.id, watched, revision]);
  useEffect(() => {
    if (!root || stale || !trusted) return;
    if (request && located) {
      useIdeMode.setState({ location: null });
      const session = sessionFor(root);
      void session.open(located.path, true, linkJump(request, linkFocus.current)).then(() => {
        if (window.innerWidth < 900) session.store.setState({ tool: null, terminal: false });
      });
    }
    if (request || !choice.revision) remember({ project: project.id, repo, worktree: root.worktreeId, revision: root.revision });
  }, [root, request, located, linkFocus, stale, choice.revision, remember, project.id, repo, trusted]);
  function refreshCheckout() {
    if (root && !stale) sessionFor(root).refresh();
    setRefresh(value => value + 1);
  }
  function choose(next: Selection) {
    useIdeMode.setState({ location: null });
    remember(next);
  }
  async function trust() {
    try {
      if (!project.trusted) useWorkspace.getState().putProject(await api.trustProject(project.id));
      else if (selected) { await reposApi().trust(project.id, selected.id); reload(); }
    } catch (error) { setMessage(errorText(error)); }
  }
  return <>
    <div className="code-title">
      <Button small tone="quiet" icon={<FolderOpen size={15} />} onClick={switchFolder} title={project.path}>{project.name}</Button>
      {repos.length > 1 && <NativeSelect aria-label="Repository" value={repo || project.id}
        options={repos.map(item => ({ label: item.name, value: item.id, disabled: !!item.clone }))}
        onChange={id => choose({ project: project.id, repo: id === project.id ? undefined : id })} />}
      {rows && rows.worktrees.length > 1 && <NativeSelect aria-label="Checkout" value={active?.id ?? ""}
        options={rows.worktrees.map(row => ({ value: row.id, label: row.name, description: [row.branch ?? row.path, row.read_only_reason === "missing" ? "Missing" : row.read_only_reason === "locked" ? "Locked" : ""].filter(Boolean).join(" · "), disabled: !row.checkout_revision }))}
        onChange={id => choose({ project: project.id, repo, worktree: id })} />}
      <IconButton label="Refresh checkout" onClick={refreshCheckout}><RotateCw size={14} /></IconButton>
    </div>
    {!trusted ? <div className="code-center"><h2>Trust this folder?</h2>
      <p>{!project.trusted ? project.path : selected?.path}</p><p>Trust allows edits and shell commands here.</p>
      {message && <p role="alert">{message}</p>}<Button onClick={() => void trust()}>Trust folder</Button></div>
    : message || (rows && (!root || stale)) ? <div className="code-center">
      <h2>{message || "Checkout unavailable"}</h2>
      {!message && noRevisions && <p>Code needs a service that provides checkout revisions. Refresh the checkout. If this continues, update the Orbyn service.</p>}
      <p>Editing paused. Unsaved changes stay in this window.</p>
      <Button onClick={switchFolder}>Choose folder</Button>
      {root && stale && <Button onClick={() => choose({ project: project.id, repo, worktree: root.worktreeId })}>Open replacement folder</Button>}
      {request && <Button onClick={() => useIdeMode.setState({ location: null })}>Cancel</Button>}
    </div>
    : root && active && rows ? <Workbench key={rootKey(root)} session={sessionFor(root)} row={active} git={rows.git && !active.is_subfolder}
      refreshed={data?.refresh ?? 0} refreshCheckout={refreshCheckout} />
    : <p className="code-center" role="status">Opening folder…</p>}
  </>;
}
