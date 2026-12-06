import { useEffect, useRef, useState, type ReactNode } from "react";
import type { Project } from "../../../../api/types";
import { useVisibleProjects, useWorkspace } from "../../../../product/state/workspace";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { Menu, type MenuItem } from "../../../../ui/Menu";
import { Presence } from "../../../../ui/Presence";
import { useCrewPreview } from "../../autopilot/approvals/useCrew";
import { Frame } from "../../shared/Frame";
import { Ic } from "../../shared/parts";

/** The project chip. With several projects it opens a short menu: the one shown is checked, and choosing another reads that project. */
export function ProjectChip({
  name,
  projects,
  current,
  onPick,
}: {
  name: string;
  projects: readonly Project[];
  current: string;
  onPick(id: string): void;
}) {
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  if (projects.length < 2) return <span className="cx-t10sel"><Ic n="folder" sm />{name}</span>;
  const items: MenuItem[] = projects.map((entry) => ({
    label: entry.name,
    icon: <Ic n="folder" sm />,
    selected: entry.id === current,
    leadCheck: true,
    onSelect: () => onPick(entry.id),
  }));
  return (
    <>
      <button
        type="button"
        className="cx-t10sel"
        aria-haspopup="menu"
        aria-expanded={at !== null}
        onClick={(event) => {
          const rect = event.currentTarget.getBoundingClientRect();
          setAt(at ? null : { x: rect.left, y: rect.bottom + 4 });
        }}
      >
        <Ic n="folder" sm />
        {name}
        <Ic n="down" sm />
      </button>
      <Presence>{at ? <Menu x={at.x} y={at.y} label="Project" items={items} minWidth={230} onClose={() => setAt(null)} /> : null}</Presence>
    </>
  );
}

/**
 * Shared project-loader and `<Frame live>` shell for the compact side-panel capacity and coverage views.
 */
export function CompactProjectFrame({
  initial,
  onProjectChange,
  children,
}: {
  initial?: string;
  onProjectChange?: (id: string) => void;
  children: (props: { project: Project; projects: readonly Project[]; onPick(id: string): void }) => ReactNode;
}) {
  const on = useCrewPreview();
  const projects = useVisibleProjects();
  const failure = useWorkspace((state) => state.projects.error);
  const refresh = useWorkspace((state) => state.refreshProjects);
  const [chosen, setChosen] = useState<string | null>(initial ?? null);

  const onProjectChangeRef = useRef(onProjectChange);
  onProjectChangeRef.current = onProjectChange;

  useEffect(() => {
    if (on) void refresh();
  }, [on, refresh]);

  useEffect(() => {
    if (initial && projects?.some((entry) => entry.id === initial)) {
      setChosen((prev) => (prev === initial ? prev : initial));
    }
  }, [initial, projects]);

  const resolved = on && projects ? (projects.find((entry) => entry.id === chosen) ?? projects[0]) : undefined;
  const resolvedId = resolved?.id;
  useEffect(() => {
    if (resolvedId) onProjectChangeRef.current?.(resolvedId);
  }, [resolvedId]);

  if (!on) return null;
  if (projects === null) {
    return (
      <Frame live>
        {failure ? (
          <ErrorState compact title="Can’t read the projects" failure={failure} onRetry={() => void refresh()} />
        ) : (
          <Loading label="Reading projects" rows={2} />
        )}
      </Frame>
    );
  }
  const project = resolved;
  if (!project) {
    return (
      <Frame live>
        <Empty title="No project to show" />
      </Frame>
    );
  }

  const onPick = (id: string) => {
    setChosen(id);
    onProjectChange?.(id);
  };

  return <Frame live>{children({ project, projects, onPick })}</Frame>;
}
