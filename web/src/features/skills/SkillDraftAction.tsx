import { DRAFT_KEY, hasNewDraft, useDraftStore } from "../../product/state/draftStore";
import { navigate } from "../../product/state/route";
import { useUi } from "../../product/state/ui";
import { useVisibleProjects } from "../../product/state/workspace";
import { NativeButton } from "../../ui/native";

/** Add a reference for review, never move a different project's unsent message or attachments. */
export function SkillDraftAction({ name, projectId }: { name: string; projectId?: string }) {
  const projects = useVisibleProjects();
  const draftProject = useUi((state) => state.draftProject);
  const text = useUi((state) => state.drafts[DRAFT_KEY]);
  const occupied = useDraftStore(() => hasNewDraft(text));
  const destination = projectId ?? draftProject;
  const project = projects?.find((item) => item.id === destination);
  if (projectId && !project) {
    return <span className="skills-subtitle" role="status">{projects ? "Project unavailable" : "Loading project…"}</span>;
  }
  const conflict = projectId && draftProject !== projectId && occupied;
  const start = () => {
    const ui = useUi.getState();
    const draft = ui.drafts[DRAFT_KEY] ?? "";
    if (projectId && projectId !== ui.draftProject) {
      if (hasNewDraft(draft)) return;
      ui.setPrefs({ draftProject: projectId });
    }
    const separator = draft && !/\s$/.test(draft) ? " " : "";
    ui.setDraft(DRAFT_KEY, `${draft}${separator}$${name} `);
    navigate({ name: "new", projectId: destination });
  };
  return (
    <div className="skills-actions">
      {conflict ? <>
        <span className="skills-subtitle">Another project has an unsent draft.</span>
        <NativeButton onClick={() => navigate({ name: "new", projectId: draftProject })}>Return to draft</NativeButton>
      </> : <>
        {project ? <span className="skills-subtitle">Draft in {project.name}</span> : null}
        <NativeButton variant="primary" onClick={start}>Use in a new chat</NativeButton>
      </>}
    </div>
  );
}
