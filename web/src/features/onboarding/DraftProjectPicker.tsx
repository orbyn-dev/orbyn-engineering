import { FolderPlus } from "lucide-react";
import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Project } from "../../api/types";
import { ProjectBadge } from "../../product/ui/badges";
import { usePopover } from "../../ui/usePopover";

const WIDTH = 288;
const HEIGHT = 320;

/** The heading's project name opens this: search, switch, or add one on the spot. */
export function DraftProjectPicker({
  projects,
  current,
  anchor,
  onPick,
  onAdd,
  onClose,
}: {
  projects: readonly Project[];
  current: string;
  anchor: DOMRect;
  onPick(project: Project): void;
  onAdd(): void;
  onClose(): void;
}) {
  const listId = useId();
  const root = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [at, setAt] = useState(0);

  const popover = usePopover({ kind: "fields", root, onClose });
  useLayoutEffect(() => input.current?.focus(), []);

  const matches = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return needle ? projects.filter((project) => project.name.toLowerCase().includes(needle) || project.path.toLowerCase().includes(needle)) : [...projects];
  }, [projects, query]);
  const count = matches.length + 1;
  const active = Math.min(at, matches.length);
  useLayoutEffect(() => {
    document.getElementById(`${listId}-${active}`)?.scrollIntoView?.({ block: "nearest" });
  }, [active, listId]);
  const choose = (index: number) => {
    const project = matches[index];
    if (!project) {
      popover.dismiss("select");
      onAdd();
    }
    else if (project.id === current) popover.dismiss("select");
    else {
      popover.dismiss("select");
      onPick(project);
    }
  };

  return (
    <div
      ref={root}
      className="filter-popup hero-picker"
      style={{
        left: Math.max(8, Math.min(window.innerWidth - WIDTH - 8, anchor.left + anchor.width / 2 - WIDTH / 2)),
        top: Math.max(8, Math.min(anchor.bottom + 4, window.innerHeight - HEIGHT - 8)),
      }}
    >
      <input
        ref={input}
        role="combobox"
        aria-expanded={true}
        aria-label="Search projects"
        aria-controls={listId}
        aria-activedescendant={`${listId}-${active}`}
        aria-autocomplete="list"
        placeholder="Search by name or path"
        value={query}
        onChange={(event) => {
          setQuery(event.target.value);
          setAt(0);
        }}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing) return;
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            setAt((active + (event.key === "ArrowDown" ? 1 : -1) + count) % count);
          } else if (event.key === "Enter") {
            event.preventDefault();
            choose(active);
          }
        }}
      />
      {matches.length === 0 ? <p className="filter-empty">No matching projects.</p> : null}
      <div id={listId} role="listbox" aria-label="Projects">
        {matches.map((project, index) => (
          <div
            key={project.id}
            id={`${listId}-${index}`}
            aria-label={project.name}
            aria-description={project.path}
            role="option"
            aria-selected={project.id === current}
            className="filter-item"
            data-active={index === active || undefined}
            onPointerEnter={() => setAt(index)}
            onClick={() => choose(index)}
          >
            <span className="filter-icon">
              <ProjectBadge name={project.name} project={project} />
            </span>
            <span className="picker-project">
              <span className="filter-name">{project.name}</span>
              <span className="picker-path" title={project.path}>{project.path}</span>
            </span>
          </div>
        ))}
        <div
          role="option"
          id={`${listId}-${matches.length}`}
          aria-selected={false}
          className="filter-item"
          data-active={active === matches.length || undefined}
          onPointerEnter={() => setAt(matches.length)}
          onClick={() => choose(matches.length)}
        >
          <span className="filter-icon">
            <FolderPlus size={16} aria-hidden />
          </span>
          <span className="filter-name">Add project</span>
        </div>
      </div>
    </div>
  );
}
