import { Download, Folder, Plus } from "lucide-react";
import { useState } from "react";
import { AppDataNoticeButton, AppDataNoticePanel } from "../../product/dataNotice/AppDataNotice";
import { navigate } from "../../product/state/route";
import { useUi } from "../../product/state/ui";
import { reopenWelcome, WELCOME_STEPS } from "../../product/state/welcomeSteps";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { Logo } from "../../product/ui/Logo";
import { ErrorState } from "../../product/ui/states";
import { NativeButton } from "../../ui/native";
import { SkillsNotice } from "./SkillsNotice";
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
  const [notice, setNotice] = useState(false);
  return (
    <div className="no-projects project-start">
      <Logo size={48} />
      <h1 tabIndex={-1} data-page-title>Open a project</h1>
      <p>Choose a folder or clone a repository to get started.</p>
      <div className="no-projects-actions">
        <NativeButton variant="primary" icon={<Folder size={16} aria-hidden />} onClick={() => setPalette("add-project")}>
          Open folder
        </NativeButton>
        <NativeButton icon={<Download size={16} aria-hidden />} onClick={() => setPalette("add-project-url")}>
          Clone repository
        </NativeButton>
        <NativeButton onClick={() => navigate({ name: "settings", section: "providers" })}>Connect provider</NativeButton>
      </div>
      {failure ? <ErrorState compact title="Couldn’t load recent projects" failure={failure}
        onRetry={() => void useWorkspace.getState().refreshProjects()} /> : null}
      {recent.length > 0 && <nav className="start-recent" aria-label="Recent projects">
        {recent.map(({ project }) => (
          <button key={project.id} type="button" onClick={() => navigate(project.trusted
            ? { name: "new", projectId: project.id } : { name: "trust", projectId: project.id, threadId: null })}>
            <strong>{project.name}</strong>
            <span title={project.path}>{project.path}</span>
          </button>
        ))}
      </nav>}
      <div className="start-secondary">
        <NativeButton size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => setPalette("add-project-new")}>New project</NativeButton>
        <NativeButton size="sm" variant="ghost" onClick={() => reopenWelcome(WELCOME_STEPS[2].at)}>Import history</NativeButton>
        <AppDataNoticeButton label="Read the app data notice" open={notice} onToggle={() => setNotice(!notice)} />
      </div>
      {notice && <div className="start-notice"><AppDataNoticePanel /></div>}
      <SkillsNotice />
    </div>
  );
}
