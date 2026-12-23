import { ChevronDown } from "lucide-react";
import type { EngineStatus, ModelInfo, Thread } from "../../../api/types";
import { shortModelName } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import type { CrewThreadMode } from "../../crew";
import { toolbarModel } from "../composer/composerConstants";
import "./studioComposer.css";

function fallbackProjectName(cwd: string): string {
  const normalized = cwd.replace(/[\\/]+$/, "");
  const parts = normalized.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? "Workspace";
}

/**
 * Quiet composer footer strip for active non-hero, non-side threads (Phase 1 · #4609).
 * Shows mono project + checkout metadata on the left and a real model-picker trigger on the right.
 */
export function ComposerMetaFooter({
  thread,
  engine,
  engineName,
  model,
  busy,
  crewEnabled,
  crewMode,
  modelPickerOpen,
  onOpenModel,
}: {
  thread: Thread;
  engine: EngineStatus | null;
  engineName: string;
  model: ModelInfo | null;
  busy: boolean;
  crewEnabled: boolean;
  crewMode: CrewThreadMode;
  modelPickerOpen: boolean;
  onOpenModel: (trigger: HTMLElement) => void;
}) {
  const projectName = useWorkspace(
    (state) => state.projects.data?.find((project) => project.id === thread.project_id)?.name ?? null,
  );
  const resolvedProject = projectName ?? fallbackProjectName(thread.cwd);
  const checkoutLabel = thread.worktree ? "worktree" : "current checkout";
  const rawModel = model?.label ?? thread.model;
  const modelValue = toolbarModel(rawModel ? shortModelName(rawModel) : engineName);
  const isTeam = crewEnabled && crewMode === "team";
  const modeLabel = isTeam ? `Team · ${modelValue}` : modelValue;
  const modelDisabled = !engine || busy;

  return (
    <div className="studio-composer-footer" data-composer-footer="quiet">
      <div className="studio-cf-left" title={thread.cwd}>
        <span className="studio-cf-project">{resolvedProject}</span>
        <span className="studio-cf-sep" aria-hidden="true">·</span>
        <span className="studio-cf-checkout">{checkoutLabel}</span>
      </div>
      <button
        type="button"
        className="studio-cf-model-btn"
        aria-haspopup="dialog"
        aria-expanded={modelPickerOpen}
        aria-label={isTeam ? `Team model: ${modelValue}` : `Model: ${modelValue}`}
        title={rawModel || modelValue}
        disabled={modelDisabled}
        onClick={(event) => onOpenModel(event.currentTarget)}
      >
        <span>{modeLabel}</span>
        <ChevronDown size={12} aria-hidden />
      </button>
    </div>
  );
}
