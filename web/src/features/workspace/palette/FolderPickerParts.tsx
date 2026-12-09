import { Check, ChevronRight, Download, Folder, GitBranch, Plus } from "lucide-react";
import { Fragment, useEffect, useState } from "react";
import type { FsEntry } from "../../../api/types";
import { Button } from "../../../ui/controls";
import { buildBreadcrumbs, fullParentPath, pathName, shortParentPath } from "./pathInput";

export function PathBreadcrumbs({
  dir,
  home,
  onSelect,
}: {
  dir: string;
  home: string | null;
  onSelect(path: string): void;
}) {
  const segments = buildBreadcrumbs(dir, home);
  const [expanded, setExpanded] = useState(false);

  useEffect(() => {
    setExpanded(false);
  }, [dir]);

  if (segments.length === 0) return null;

  const collapse = segments.length > 5 && !expanded;
  const sep = dir.includes("\\") && !dir.includes("/") ? "\\" : "/";
  const hiddenPath = collapse ? segments.slice(1, -3).map((seg) => seg.label).join(sep) : undefined;
  const visible = collapse ? [segments[0]!, null, ...segments.slice(-3)] : segments;

  return (
    <nav className="add-project-crumbs" aria-label="Breadcrumb">
      {visible.map((seg, idx) => {
        const isLast = idx === visible.length - 1;
        return (
          <Fragment key={seg ? seg.path : "ellipsis"}>
            {idx > 0 ? <ChevronRight size={12} aria-hidden /> : null}
            {seg === null ? (
              <button
                type="button"
                className="add-project-crumb-ellipsis"
                aria-label="Show full path"
                title={hiddenPath}
                onClick={() => setExpanded(true)}
              >
                …
              </button>
            ) : isLast ? (
              <span className="add-project-crumb-current" aria-current="location">
                {seg.label}
              </span>
            ) : (
              <button type="button" className="add-project-crumb" onClick={() => onSelect(seg.path)}>
                {seg.label}
              </button>
            )}
          </Fragment>
        );
      })}
    </nav>
  );
}

export function CurrentFolderStrip({
  path,
  home,
  isGit,
  alreadyAdded,
  adding,
  busy,
  onAdd,
}: {
  path: string;
  home: string | null;
  isGit: boolean;
  alreadyAdded: boolean;
  adding: boolean;
  busy: boolean;
  onAdd(): void;
}) {
  const name = pathName(path);
  const parentLabel = shortParentPath(path, home);
  const fullParentLabel = fullParentPath(path, home);

  return (
    <div className="add-project-current">
      <div className="add-project-current-info">
        <span className="add-project-current-icon" aria-hidden>
          {isGit ? <GitBranch size={16} aria-hidden /> : <Folder size={16} aria-hidden />}
        </span>
        <div className="add-project-current-text">
          <div className="add-project-current-title">
            <span className="add-project-current-name">{name}</span>
            {isGit ? <span className="add-project-git-badge">Git repo</span> : null}
          </div>
          {parentLabel ? (
            <span className="add-project-current-parent" title={fullParentLabel ?? undefined}>
              {parentLabel}
            </span>
          ) : null}
        </div>
      </div>
      <div className="add-project-current-action">
        {alreadyAdded ? (
          <span className="add-project-added-pill">
            <Check size={12} aria-hidden /> Added
          </span>
        ) : (
          <Button small tone="primary" busy={adding} disabled={busy} onClick={onAdd}>
            Add &ldquo;{name}&rdquo;
          </Button>
        )}
      </div>
    </div>
  );
}

export function SubfolderRow({
  entry,
  shortPath,
  active,
  alreadyAdded,
  adding,
  busy,
  onHover,
  onOpen,
  onAdd,
}: {
  entry: FsEntry;
  shortPath: string;
  active: boolean;
  alreadyAdded: boolean;
  adding: boolean;
  busy: boolean;
  onHover(): void;
  onOpen(): void;
  onAdd(): void;
}) {
  return (
    <div className="add-project-entry" data-active={active || undefined} onMouseMove={onHover}>
      <button type="button" className="add-project-entry-open" onClick={onOpen} title={shortPath}>
        {entry.is_git ? <GitBranch size={15} aria-hidden /> : <Folder size={15} aria-hidden />}
        <span className="palette-title add-project-entry-name">{entry.name}</span>
        {entry.is_git ? <span className="add-project-git-badge">Git repo</span> : null}
        {!entry.is_git && !alreadyAdded ? <ChevronRight size={14} className="add-project-chevron" aria-hidden /> : null}
      </button>
      {alreadyAdded ? (
        <span className="add-project-added-pill">
          <Check size={12} aria-hidden /> Added
        </span>
      ) : entry.is_git ? (
        <button
          type="button"
          className="add-project-inline-add"
          aria-label={`Add ${entry.name}`}
          disabled={busy}
          aria-busy={adding || undefined}
          onClick={onAdd}
        >
          Add
        </button>
      ) : null}
    </div>
  );
}

export function SecondaryActionsFooter({
  activeIndex,
  baseIndex,
  onHover,
  onNew,
  onClone,
}: {
  activeIndex: number;
  baseIndex: number;
  onHover(index: number): void;
  onNew(): void;
  onClone(): void;
}) {
  const items = [
    { icon: <Plus size={15} aria-hidden />, title: "New project", hint: "README and first commit", run: onNew },
    { icon: <Download size={15} aria-hidden />, title: "Clone a repository", hint: "Git URL or owner/name", run: onClone },
  ];
  return (
    <div className="add-project-footer">
      <div className="add-project-sep" role="separator" />
      {items.map((action, at) => (
        <button
          key={action.title}
          type="button"
          className="add-project-secondary"
          data-active={activeIndex === baseIndex + at || undefined}
          onMouseMove={() => onHover(baseIndex + at)}
          onClick={action.run}
        >
          {action.icon}
          <span className="palette-title">{action.title}</span>
          <span className="add-project-hint">{action.hint}</span>
        </button>
      ))}
    </div>
  );
}
