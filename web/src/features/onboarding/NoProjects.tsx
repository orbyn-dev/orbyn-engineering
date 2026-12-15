import { Download, Folder, Plus } from "lucide-react";
import { useUi } from "../../product/state/ui";
import { NativeButton } from "../../ui/native";
import { SkillsNotice } from "./SkillsNotice";
import "./onboarding.css";

/** The app with nothing to work on yet. The welcome steps open once on a new device. */
export function NoProjects() {
  const setPalette = useUi((state) => state.setPalette);
  return (
    <div className="no-projects">
      <h1 tabIndex={-1} data-page-title>
        Add your first project
      </h1>
      <div className="no-projects-actions">
        <NativeButton size="sm" icon={<Plus size={13} strokeWidth={1.5} aria-hidden />} onClick={() => setPalette("add-project-new")}>
          New project
        </NativeButton>
        <NativeButton size="sm" icon={<Download size={13} strokeWidth={1.5} aria-hidden />} onClick={() => setPalette("add-project-url")}>
          Clone a repository
        </NativeButton>
        <NativeButton variant="primary" size="sm" icon={<Folder size={13} strokeWidth={1.5} aria-hidden />} onClick={() => setPalette("add-project")}>
          Add a folder
        </NativeButton>
      </div>
      <SkillsNotice />
    </div>
  );
}
