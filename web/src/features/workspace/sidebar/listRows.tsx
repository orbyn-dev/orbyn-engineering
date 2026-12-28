import { ChevronRight, FilePen, Plus, ShieldAlert, X } from "lucide-react";
import type { ReactNode } from "react";
import type { Project } from "../../../api/types";
import { DRAFT_KEY, hasNewDraft, useDraftStore } from "../../../product/state/draftStore";
import { useConnection } from "../../../product/state/connection";
import { routeHref, type Route } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { ProjectBadge } from "../../../product/ui/badges";
import { deriveProjectIdentity } from "../../../product/projects/projectIdentity";
import { Collapsible } from "../../../ui/Collapsible";
import type { DropSection } from "./groups";
import { pushUndo } from "./threadUndo";
import { TranscriptDropHint, useProjectFileDrop } from "./projectFileDrop";

/** A project with no threads yet still needs a way in, and its trust state shown. */
export function EmptyProjectRow({ project }: { project: Project }) {
  const target: Route = project.trusted
    ? { name: "project", projectId: project.id }
    : { name: "trust", projectId: project.id, threadId: null };
  return (
    <li>
      <a
        className="thread-row"
        href={routeHref(target)}
        data-untrusted={!project.trusted || undefined}
        aria-label={project.trusted ? `Open ${project.name}` : `Review trust for ${project.name}`}
      >
        <ProjectBadge name={project.name} project={project} />
        {/* One status at a time: trust comes first; untrusted rows stack the warning below the name so it never crushes it. */}
        {project.trusted ? (
          <>
            <span className="thread-row-title">{project.name}</span>
            <span className="group-count" aria-label="0 threads">0</span>
          </>
        ) : (
          <span className="empty-project-text">
            <span className="thread-row-title">{project.name}</span>
            <span className="row-status tone-warn" title="Folder not trusted">
              <ShieldAlert size={12} aria-hidden />
              Not trusted
            </span>
          </span>
        )}
      </a>
    </li>
  );
}

/** The unsent draft, reachable from anywhere; discarding it keeps it for the undo. */
export function DraftRow({ route }: { route: Route }) {
  const text = useUi((state) => state.drafts[DRAFT_KEY] ?? "");
  const projectId = useUi((state) => state.draftProject);
  const files = useDraftStore((state) => state.files);
  const snapShots = useDraftStore((state) => state.snapShots);
  const launch = useDraftStore((state) => state.launch);
  const missingAttachments = useDraftStore((state) => state.missingAttachments);
  if (route.name === "new" || route.name === "home" || (!text.trim() && !files.length && !snapShots.length && !missingAttachments && !launch)) return null;
  const discard = () => {
    const { setDraft, setPrefs, pushToast } = useUi.getState();
    const { reuseWorktree, currentCheckout } = useDraftStore.getState();
    if (launch?.phase === "sending") return;
    setDraft(DRAFT_KEY, "");
    useDraftStore.setState({ files: [], snapShots: [], missingAttachments: false, launch: null, reuseWorktree: null, currentCheckout: false });
    pushUndo("Discarded", async () => {
      if (hasNewDraft(useUi.getState().drafts[DRAFT_KEY])) {
        pushToast("A newer draft is open. It was left unchanged.", "needs");
        return;
      }
      setPrefs({ draftProject: projectId });
      setDraft(DRAFT_KEY, text);
      useDraftStore.setState({ files, snapShots, missingAttachments, launch, reuseWorktree, currentCheckout });
    });
  };
  return (
    <li className="draft-row">
      <a className="thread-row" href={routeHref({ name: "new", projectId })}>
        <FilePen size={14} aria-hidden />
        <span className="thread-row-title">{text.trim().split("\n")[0] || (missingAttachments ? "Reattach files" : snapShots.length ? `${files.length + snapShots.length} attachments` : files.length ? `${files.length} files` : "Review send")}</span>
        <span className="row-trailing">
          <span className="row-rest">
            <span className="row-age">Unsent</span>
          </span>
          <span className="row-actions">
            <button
              type="button"
              className="row-action"
              aria-label="Discard draft"
              disabled={launch?.phase === "sending"}
              title="Discard draft"
              onClick={(event) => {
                event.preventDefault();
                event.stopPropagation();
                discard();
              }}
            >
              <X size={14} aria-hidden />
            </button>
          </span>
        </span>
      </a>
    </li>
  );
}

export function Group({
  id,
  label,
  count,
  defaultOpen,
  dropSection,
  forceOpen,
  children,
}: {
  id: string;
  label: string;
  count: number;
  defaultOpen: boolean;
  dropSection?: DropSection;
  forceOpen?: boolean;
  children: ReactNode;
}) {
  const open = useUi((state) => state.groups[id] ?? defaultOpen);
  const toggle = useUi((state) => state.toggleGroup);
  return (
    <div className="group" data-drop-section={dropSection ?? "none"}>
      <Collapsible
        open={open || forceOpen === true}
        onOpenChange={() => toggle(id, defaultOpen)}
        summaryClassName="group-head"
        summary={
          <>
            <span>{label}</span>
            <span className="group-count">{count}</span>
            <ChevronRight size={14} className="chev" aria-hidden />
          </>
        }
      >
        <ul className="thread-list group-list">{children}</ul>
      </Collapsible>
    </div>
  );
}

export function DragBoundary({ label, section, active }: { label: string; section: DropSection; active: boolean }) {
  return (
    <li className="drag-boundary" data-drop-section={section} data-active={active || undefined}>
      <span>{label}</span>
    </li>
  );
}

export function DropPlaceholder({ label, section, active }: { label: string; section: DropSection; active: boolean }) {
  return (
    <li className="drop-placeholder" data-drop-section={section} data-active={active || undefined}>
      {label}
    </li>
  );
}

export function FolderHeader({
  project,
  label,
  collapsed,
  count,
  needs,
  inboxProject = project.id,
  onToggle,
  onMenu,
}: {
  project: Project;
  label: string;
  collapsed: boolean;
  count: number;
  /** Threads in the folder that wait on the person. */
  needs: number;
  inboxProject?: string | null;
  onToggle(): void;
  onMenu(event: React.MouseEvent): void;
}) {
  const drop = useProjectFileDrop(project);
  const crewPreview = useConnection((state) => state.crewPreview);
  return (
    <li
      className="folder-head"
      data-empty={count === 0 || undefined}
      data-file-over={drop.over || undefined}
      {...drop.handlers}
    >
      <button
        type="button"
        className="folder-toggle"
        aria-expanded={!collapsed}
        onClick={onToggle}
        onContextMenu={(event) => {
          event.preventDefault();
          onMenu(event);
        }}
      >
        <ChevronRight size={12} className="chev folder-chev" aria-hidden />
        {project.project_icon ? (
          <ProjectBadge name={project.name} project={project} />
        ) : (
          <span className={`project-swatch project-color-${deriveProjectIdentity(project.name).color}`} aria-hidden />
        )}
        <span className="folder-name">{label}</span>
        <span className="group-count">{count}</span>
      </button>
      {needs > 0 ? (
        crewPreview ? (
          <a className="folder-needs" href={routeHref({ name: "crew", tab: "inbox", ...(inboxProject ? { repo: inboxProject } : {}) })} title={inboxProject ? `Open Inbox for ${label}` : "Open Inbox for all projects"}>
            <span aria-hidden>{needs}</span>
            <span className="sr-only">{needs} waiting on you in {label}</span>
          </a>
        ) : (
          <span className="folder-needs" title={`${needs} waiting on you in ${label}`}>
            <span aria-hidden>{needs}</span>
            <span className="sr-only">{needs} waiting on you in {label}</span>
          </span>
        )
      ) : null}
      <a
        className="icon-btn folder-new"
        href={routeHref({ name: "new", projectId: project.id })}
        aria-label={`New chat in ${project.name}`}
        title={`New chat in ${project.name}`}
      >
        <Plus size={14} aria-hidden />
      </a>
      {drop.hint ? <TranscriptDropHint hint={drop.hint} /> : null}
    </li>
  );
}
