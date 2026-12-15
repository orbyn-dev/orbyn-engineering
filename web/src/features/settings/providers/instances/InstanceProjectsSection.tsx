import { useWorkspace } from "../../../../product/state/workspace";

/**
 * Optional per-project allowlist for a provider instance.
 * Empty selection means enabled for all projects.
 */
export function InstanceProjectsSection({
  selected,
  onChange,
  disabled,
}: {
  selected: string[];
  onChange(next: string[]): void;
  disabled?: boolean;
}) {
  const projects = useWorkspace((state) => state.projects.data) ?? [];
  if (projects.length === 0) return null;

  const toggle = (projectId: string) => {
    const next = selected.includes(projectId)
      ? selected.filter((id) => id !== projectId)
      : [...selected, projectId];
    onChange(next);
  };

  return (
    <section className="inst-section" aria-label="Project scope">
      <div className="inst-section-head">
        <div>
          <span className="inst-section-title">Project scope</span>
          <small className="inst-section-hint">
            {selected.length === 0
              ? "Enabled for all projects. Select specific projects to limit where this instance appears."
              : `Enabled for ${selected.length} ${selected.length === 1 ? "project" : "projects"}.`}
          </small>
        </div>
      </div>
      <div className="inst-projects-list" role="group" aria-label="Enabled projects">
        {projects.map((project) => {
          const checked = selected.includes(project.id);
          return (
            <label key={project.id} className="inst-project-item">
              <input
                type="checkbox"
                checked={checked}
                disabled={disabled}
                onChange={() => toggle(project.id)}
              />
              <span className="inst-project-name">{project.name}</span>
            </label>
          );
        })}
      </div>
    </section>
  );
}
