import { Download, Folder, Plus } from "lucide-react";
import { navigate } from "../../product/state/route";
import { useUi } from "../../product/state/ui";
import { reopenWelcome, WELCOME_STEPS } from "../../product/state/welcomeSteps";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { Logo } from "../../product/ui/Logo";
import { ErrorState } from "../../product/ui/states";
import { NativeButton } from "../../ui/native";
import { SkillsNotice } from "./SkillsNotice";
import { PointAndChatTip } from "./pointAndChat/PointAndChatTip";
import { recentProjects } from "./welcomeModel";
import "./onboarding.css";
import "./styles/start.css";

/** Opening a workspace does not require account setup, an import or a new chat. */
export function NoProjects() {
  const setPalette = useUi((state) => state.setPalette);
  const projects = useVisibleProjects();
  const threads = useWorkspace((state) => state.threads);
  const failure = useWorkspace((state) => state.projects.error);
  const recent = recentProjects(projects ?? [], threads);
  return (
    <div className="no-projects project-start" data-launchpad="warm">
      <Logo size={48} />
      <h1 tabIndex={-1} data-page-title>Open a project</h1>
      <p>What are we working on today? Open a local folder or pick up a recent project.</p>
      <div className="no-projects-actions">
        <NativeButton variant="primary" icon={<Folder size={16} aria-hidden />} onClick={() => setPalette("add-project")}>
          Open folder
        </NativeButton>
      </div>
      {failure ? <ErrorState compact title="Couldn’t load recent projects" failure={failure}
        onRetry={() => void useWorkspace.getState().refreshProjects()} /> : null}
      {recent.length > 0 && (
        <nav className="start-recent start-recent-cards" aria-label="Recent projects">
          {recent.map(({ project }) => (
            <button key={project.id} type="button" className="start-recent-card" onClick={() => navigate(project.trusted
              ? { name: "new", projectId: project.id } : { name: "trust", projectId: project.id, threadId: null })}>
              <strong>{project.name}</strong>
              <span title={project.path}>{project.path}</span>
            </button>
          ))}
        </nav>
      )}
      <div className="start-secondary">
        <NativeButton size="sm" variant="ghost" icon={<Download size={14} aria-hidden />} onClick={() => setPalette("add-project-url")}>Clone repository</NativeButton>
        <NativeButton size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => setPalette("add-project-new")}>New project</NativeButton>
        <NativeButton size="sm" variant="ghost" onClick={() => navigate({ name: "settings", section: "providers" })}>Connect provider</NativeButton>
        <NativeButton size="sm" variant="ghost" onClick={() => reopenWelcome(WELCOME_STEPS[2].at)}>Import history</NativeButton>
      </div>
      <SkillsNotice />
      <PointAndChatTip />
    </div>
  );
}
