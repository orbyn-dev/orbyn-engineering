import { Ellipsis, GitBranch, Plus } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api } from "../../api/client";
import type { Project } from "../../generated/Project";
import { useWorkspace } from "../../product/state/workspace";
import { ContextMenu, NativeButton, StatusPill, type ContextMenuSection } from "../../ui/native";
import { reposApi, useRepos } from "./api";
import type { RepoRow, ReposView } from "./contract";
import { AddFolderDialog, CancelCloneDialog, CloneDialog, CreateDialog, RemoveDialog, SetupGitDialog, TrustDialog } from "./Dialogs";
import { canSendPersonKey } from "../../api/personKey";
import { CompatibilitySection } from "./compat/CompatibilitySection";
import { PublishDialog } from "./Publish";
import { ScanDialog, type ScanMode } from "./Scan";
import { branchText, cloneText, plain, repoState, STATE_LABEL } from "./model";
import "./repos.css";

type Open =
  | { kind: "add-folder" | "clone" | "create" }
  | { kind: "scan"; mode: ScanMode }
  | { kind: "project-git" }
  | { kind: "publish" | "remove" | "trust" | "git" | "cancel-clone"; repo: RepoRow };

const CLONE_POLL_MS = 2000;

function Row({ row, disabled, menuOpen, onAction, onMenu }: { row: RepoRow; disabled: boolean; menuOpen: boolean; onAction(kind: "trust" | "git" | "cancel-clone", row: RepoRow): void; onMenu(anchor: HTMLElement, row: RepoRow): void }) {
  const state = repoState(row);
  const note = cloneText(row);
  const name = plain(row.name);
  return (
    <li className="repos-row" data-state={state}>
      <span className="repos-name">{name}</span>
      <code className="repos-path" title={plain(row.path)}>{plain(row.path)}</code>
      <span className="repos-branch">
        {row.branch ? <><GitBranch size={13} aria-hidden />{plain(row.branch)}</> : branchText(row)}
      </span>
      <span className="repos-state">
        {note ? (
          <StatusPill tone={row.clone?.state === "failed" ? "failed" : "working"} label={note} />
        ) : (
          <StatusPill tone={state === "trusted" ? "done" : state === "untrusted" ? "waiting" : "idle"} label={STATE_LABEL[state]} />
        )}
        {row.clone?.state === "cloning" ? <NativeButton size="sm" disabled={disabled} aria-label={`Cancel cloning ${name}`} onClick={() => onAction("cancel-clone", row)}>Cancel</NativeButton> : null}
        {!note && state === "untrusted" ? <NativeButton size="sm" disabled={disabled} aria-label={`Trust… ${name}`} onClick={() => onAction("trust", row)}>Trust…</NativeButton> : null}
        {!note && state === "not_git" ? <NativeButton size="sm" variant="ghost" disabled={disabled} aria-label={`Set up Git for ${name}`} onClick={() => onAction("git", row)}>Set up Git</NativeButton> : null}
        <NativeButton
          variant="ghost"
          size="sm"
          className="icon-btn"
          aria-label={`Actions for ${name}`}
          title={`Actions for ${name}`}
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          disabled={disabled}
          icon={<Ellipsis size={16} aria-hidden />}
          onClick={(event) => onMenu(event.currentTarget, row)}
        />
      </span>
    </li>
  );
}

/**
 * The folder of a project added without Git, as the designs draw it on a repository row (`t3gap-repos-settings`): the name,
 * the folder, "Not a Git repository" where a branch would stand, its state, and Set up Git. It is drawn only for a service
 * with no repository routes, and only for a trusted project, so it never offers a write the service would refuse.
 */
function OwnFolderRow({ project, disabled, onSetup }: { project: Project; disabled: boolean; onSetup(): void }) {
  const state = repoState(project);
  const name = plain(project.name);
  return (
    <li className="repos-row" data-state={state}>
      <span className="repos-name">{name}</span>
      <code className="repos-path" title={plain(project.path)}>{plain(project.path)}</code>
      <span className="repos-branch">{branchText(project)}</span>
      <span className="repos-state">
        <StatusPill tone="idle" label={STATE_LABEL[state]} />
        <NativeButton size="sm" variant="ghost" disabled={disabled} aria-label={`Set up Git for ${name}`} onClick={onSetup}>Set up Git</NativeButton>
      </span>
    </li>
  );
}

/**
 * The Repositories group of project settings. While the service reports the project's repositories it draws those rows;
 * a service with no repository routes (docs/multi-repo.md off) has one repository, the project's own folder, and a folder
 * added without Git offers Set up Git on it. Every write goes through a dialog the person confirms, one click one write, and
 * an untrusted repository is only ever trusted by its own dialog.
 */
export function RepositoriesSection({ projectId, projectName, disabled = false }: { projectId: string; projectName: string; disabled?: boolean }) {
  const { view, reload, settled, scopeKey } = useRepos(projectId);
  const project = useWorkspace((state) => state.projects.data?.find((entry) => entry.id === projectId) ?? null);
  const putProject = useWorkspace((state) => state.putProject);
  const kept = useRef<{ scopeKey: string; view: ReposView } | null>(null);
  if (view) kept.current = { scopeKey, view };
  const shown = view ?? (kept.current?.scopeKey === scopeKey ? kept.current.view : null);
  const [open, setOpen] = useState<Open | null>(null);
  const [menu, setMenu] = useState<{ key: string; x: number; y: number; sections: ContextMenuSection[] } | null>(null);
  const menuAnchorRef = useRef<HTMLElement | null>(null);
  const cloning = shown?.repositories.some((row) => row.clone?.state === "cloning") ?? false;
  useEffect(() => {
    if (!cloning) return;
    const poll = () => {
      if (!document.hidden) reload();
    };
    const onVisibilityChange = () => {
      if (!document.hidden) reload();
    };
    const timer = setInterval(poll, CLONE_POLL_MS);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [cloning, reload]);
  // A service with no repository routes has one repository: the project's own folder. Only a trusted folder without Git
  // has a write to offer, so an untrusted or already-Git project draws nothing and no write is offered on a guess.
  const own = !shown && settled && project?.trusted === true && !project.is_git ? project : null;
  if (!shown && own === null) return null;
  const done = () => { setOpen(null); reload(); };
  const place = (anchor: HTMLElement) => { const box = anchor.getBoundingClientRect(); return { x: box.left, y: box.bottom + 4 }; };
  const rowSections = (row: RepoRow): ContextMenuSection[] => {
    const state = repoState(row);
    const primary = [
      ...(canSendPersonKey() && state === "trusted" && !row.has_remote && row.clone === null ? [{ id: "publish", label: "Publish repository…", onSelect: () => setOpen({ kind: "publish", repo: row }) }] : []),
      ...(state === "untrusted" && row.clone === null ? [{ id: "trust", label: "Trust this folder…", onSelect: () => setOpen({ kind: "trust", repo: row }) }] : []),
    ];
    return [
      ...(primary.length > 0 ? [{ id: "actions", items: primary }] : []),
      { id: "remove", items: [{ id: "remove", label: "Remove from project…", destructive: true, onSelect: () => setOpen({ kind: "remove", repo: row }) }] },
    ];
  };
  const common = { projectId, onClose: () => setOpen(null), onDone: done };
  return (
    <section className="setting-group repos" aria-label="Repositories">
      <div className="set-bh"><b>Repositories</b></div>
      <ul className="repos-list">
        {shown ? shown.repositories.map((row) => (
          <Row key={row.id} row={row} disabled={disabled} menuOpen={menu?.key === row.id} onAction={(kind, target) => setOpen({ kind, repo: target })}
            onMenu={(anchor, target) => {
              menuAnchorRef.current = anchor;
              const pos = place(anchor);
              setMenu((prev) => (prev?.key === target.id ? null : { key: target.id, ...pos, sections: rowSections(target) }));
            }} />
        )) : own ? <OwnFolderRow project={own} disabled={disabled} onSetup={() => setOpen({ kind: "project-git" })} /> : null}
      </ul>
      {shown && shown.repositories.length === 0 ? <p className="field-hint">No repositories yet.</p> : null}
      {shown ? <div className="form-actions">
        <NativeButton size="sm" disabled={disabled} icon={<Plus size={13} aria-hidden />} aria-haspopup="menu" aria-expanded={menu?.key === "add-repo"}
          onClick={(event) => {
            menuAnchorRef.current = event.currentTarget;
            const pos = place(event.currentTarget);
            setMenu((prev) => (prev?.key === "add-repo" ? null : { key: "add-repo", ...pos, sections: [{
            id: "add-repo",
            items: [
              { id: "add-folder", label: "Add a folder…", onSelect: () => setOpen({ kind: "add-folder" }) },
              { id: "scan-folder", label: "Scan a folder…", onSelect: () => setOpen({ kind: "scan", mode: "folder" }) },
              { id: "scan-workspace", label: "Import a .code-workspace file…", onSelect: () => setOpen({ kind: "scan", mode: "workspace" }) },
              { id: "create", label: "Create a new folder…", onSelect: () => setOpen({ kind: "create" }) },
              { id: "clone", label: "Clone a repository…", onSelect: () => setOpen({ kind: "clone" }) },
            ],
          }] }));
          }}>Add repository</NativeButton>
      </div> : null}
      <ContextMenu
        open={menu !== null}
        anchorRef={menuAnchorRef}
        position={menu ? { x: menu.x, y: menu.y } : null}
        ariaLabel="Repository"
        sections={menu?.sections ?? []}
        onClose={() => setMenu(null)}
      />
      {open?.kind === "add-folder" ? <AddFolderDialog {...common} /> : null}
      {open?.kind === "scan" ? <ScanDialog projectId={projectId} projectName={projectName} mode={open.mode} onClose={() => setOpen(null)} onChanged={reload} /> : null}
      {open?.kind === "clone" && shown ? <CloneDialog {...common} projectName={projectName} directory={shown.clone_directory} /> : null}
      {open?.kind === "create" && shown ? <CreateDialog {...common} projectName={projectName} directory={shown.clone_directory} /> : null}
      {open?.kind === "cancel-clone" ? <CancelCloneDialog {...common} repo={open.repo} /> : null}
      {open?.kind === "publish" ? <PublishDialog {...common} onDone={reload} repo={open.repo} /> : null}
      {open?.kind === "remove" ? <RemoveDialog {...common} projectName={projectName} repo={open.repo} /> : null}
      {open?.kind === "trust" ? <TrustDialog {...common} repo={open.repo} /> : null}
      {open?.kind === "git" ? <SetupGitDialog name={open.repo.name} path={open.repo.path} onClose={common.onClose} onDone={common.onDone}
        setup={() => reposApi().setupGit(projectId, open.repo.id)} /> : null}
      {open?.kind === "project-git" && own ? <SetupGitDialog name={own.name} path={own.path} onClose={common.onClose} onDone={common.onDone}
        setup={async () => { putProject(await api.initProjectGit(projectId)); }} /> : null}
      {shown && shown.repositories.filter((row) => row.trusted && row.is_git).length >= 2 ? (
        <CompatibilitySection projectId={projectId} repos={shown.repositories} disabled={disabled} />
      ) : null}
    </section>
  );
}
