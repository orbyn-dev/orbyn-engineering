import { useCrewSettingsReads } from "./useCrewSettingsReads";
import { useEffect, useId, useMemo, useState } from "react";
import type { ChiefCommsMode } from "../../../generated/ChiefCommsMode";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { NativeButton, NativeSelect, StatusPill, ToggleSwitch, type StatusPillTone } from "../../../ui/native";
import { FaceStylePicker } from "../bot-faces";
import { isCoreRoleId, type CustomBotRole } from "../home/botRole";
import { CrewProjectSetupForm } from "../home/CrewProjectSetup";
import { toWireProvider } from "../home/crewProfileCodec";
import { DEFAULT_CHIEF_WAKE_CEILING } from "../home/execution/crewExecutionPolicy";
import { loadBotSelection, saveBotSelection } from "../home/selection/crewSelectionActions";
import { selectionPreflightError } from "../home/selection/crewSelection";
import { useCrewSelection } from "../home/selection/useCrewSelection";
import { useLegacySelectionMigration } from "../home/selection/useLegacySelectionMigration";
import {
  CREW_PROVIDERS,
  isAuthoritativeEngineModels,
  normalizeProviderName,
  useCrewProfiles,
  type BotAnimMode,
  type CrewRoleConfig,
  type CrewThreadMode,
  type WorktreeCleanup,
} from "../home/crewProfileStore";
import { DeviceNotifications } from "../notify/DeviceNotifications";
import { CrewAdvancedLimits } from "./CrewAdvancedLimits";
import { CrewTemplateTable } from "./CrewTemplateTable";
import { PerBotEditorModal } from "./PerBotEditorModal";
import {
  AddCustomRoleControl,
  CrewAdvancedGroup,
  CrewProjectsSummary,
  CrewSaveFeedback,
  CrewSegmented,
  SettingLine,
  WORKTREE_CLEANUP_OPTIONS,
  type NewRoleFaceDraft,
} from "./CrewSettingsControls";
import "./crewSettings.css";
import "./crewExecutionPolicy.css";

export function CrewSettingsPage({ projectId, onProjectChange }: { projectId?: string; onProjectChange?: (value: string) => void }) {
  const scopeSelectId = useId();
  const { data: rawProjects, loading: loadingProjects } = useWorkspace((state) => state.projects);
  const engines = useWorkspace((state) => state.engines.data);
  const byEngine = useModelStore((state) => state.byEngine);
  const loadModels = useModelStore((state) => state.load);

  useEffect(() => {
    for (const entry of engines ?? []) {
      if (entry.installed !== false && !entry.instance_of) {
        void loadModels(entry.id);
      }
    }
  }, [engines, loadModels]);

  const liveModelsFor = (provider: string) => {
    const entry = byEngine[toWireProvider(provider)];
    return isAuthoritativeEngineModels(entry) ? entry.models : undefined;
  };

  const global = useCrewProfiles((state) => state.global);
  const projects = useCrewProfiles((state) => state.projects);
  const setGlobal = useCrewProfiles((state) => state.setGlobal);
  const updateGlobalRole = useCrewProfiles((state) => state.updateGlobalRole);
  const addGlobalRole = useCrewProfiles((state) => state.addGlobalRole);
  const removeGlobalRole = useCrewProfiles((state) => state.removeGlobalRole);
  const resetProjectToDefaults = useCrewProfiles((state) => state.resetProjectToDefaults);

  const projectsList = useMemo(() => (rawProjects ?? []).filter((project) => !project.library && !project.scratch), [rawProjects]);
  const [localProjectId, setLocalProjectId] = useState("");
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [editingRoleId, setEditingRoleId] = useState<string | null>(null);
  const [resetRevision, setResetRevision] = useState(0);
  const selectedProject = useMemo(() => projectsList.find((project) => project.id === (projectId ?? localProjectId)) ?? null, [projectsList, projectId, localProjectId]);
  const isProjectScope = selectedProject !== null;
  const projectIdsKey = useMemo(() => projectsList.map((project) => project.id).join(","), [projectsList]);

  const unavailable = (projectId !== undefined || Boolean(localProjectId)) && !selectedProject;
  const reads = useCrewSettingsReads(projectIdsKey, (projectId ?? localProjectId) || null);
  const providerChoices = useMemo(() => {
    const set = new Set<string>(CREW_PROVIDERS);
    for (const entry of engines ?? []) {
      if (!entry.instance_of) set.add(normalizeProviderName(entry));
    }
    return [...set];
  }, [engines]);

  const storedProjectProfile = isProjectScope ? projects[selectedProject.id] : undefined;
  const hasProjectOverride = Boolean(storedProjectProfile && !storedProjectProfile.useGlobalDefaults);
  const savedRoleIds = useCrewProfiles((state) => state.savedGlobalRoleIds);
  const selection = useCrewSelection("global", reads.globalReady ? savedRoleIds.join(",") : "", (id) =>
    loadBotSelection("global", id),
  );
  useLegacySelectionMigration(
    "global",
    global.roles,
    byEngine,
    selection.views,
    selection.updateView,
    selection.isCurrentScope,
    !isProjectScope && reads.ready && !unavailable,
  );

  const selectProject = (value: string) => {
    (onProjectChange ?? setLocalProjectId)(value);
  };

  const handleRemoveGlobalRole = (id: string) => {
    if (isCoreRoleId(id)) return;
    removeGlobalRole(id);
  };

  const handleUpdateGlobalRole = (id: string, patch: Partial<CrewRoleConfig>) => {
    selection.setError("");
    if ("provider" in patch || "model" in patch) selection.clearView(id);
    updateGlobalRole(id, patch);
  };

  const handleGlobalEffortChange = async (id: string, effortId: string | null) => {
    const role = global.roles.find((candidate) => candidate.id === id);
    if (!role) return;
    selection.setError("");
    const view = selection.views[id];
    const preflight = selectionPreflightError(role, view, { [id]: effortId }, byEngine);
    if (preflight) {
      selection.setError(preflight);
      return;
    }
    selection.chooseEffort(id, effortId);
    let updated;
    try {
      updated = await saveBotSelection("global", id, role, view, effortId ?? undefined);
    } catch (error) {
      if (selection.isCurrentScope("global")) {
        selection.clearEffort(id);
        selection.setError(
          error instanceof Error
            ? error.message
            : "Couldn’t save that effort. Choose an offered value and try again.",
        );
      }
      return;
    }
    selection.updateView("global", id, updated);
    reads.refresh(null);
  };

  const handleAddGlobalRole = (roleType: CustomBotRole, face: NewRoleFaceDraft) => {
    const initialSavedFace =
      face?.face_shape && face?.face_color
        ? { face_shape: face.face_shape, face_color: face.face_color }
        : undefined;
    const initialStyle = face?.faceStyle ?? global.defaultFaceStyle;
    addGlobalRole(
      roleType,
      initialSavedFace || face?.faceStyle
        ? { faceStyle: initialStyle, savedFace: initialSavedFace }
        : undefined,
    );
  };

  const setGlobalMaxParallelBots = (next: number) => {
    setGlobal({ maxParallelBots: Math.min(8, Math.max(1, next)) });
  };

  const scopeBadgeText = !isProjectScope
    ? "Global defaults"
    : storedProjectProfile?.status === "probing"
      ? "Scanning…"
      : storedProjectProfile?.status === "proposed"
        ? "Proposal ready"
        : hasProjectOverride
          ? "Project override"
          : storedProjectProfile && storedProjectProfile.status !== "unconfigured"
            ? "Using global defaults"
            : "Not set up yet";

  const scopeBadgeTone: StatusPillTone = !isProjectScope
    ? "idle"
    : storedProjectProfile?.status === "probing" || hasProjectOverride
      ? "working"
      : storedProjectProfile?.status === "proposed" || !storedProjectProfile || storedProjectProfile.status === "unconfigured"
        ? "waiting"
        : "idle";

  if (unavailable) {
    if (loadingProjects) return <p role="status">Loading project…</p>;
    return (
      <div className="empty">
        <p role="alert">This project is unavailable. Crew settings for other projects are unchanged.</p>
        <NativeButton variant="secondary" size="sm" onClick={() => selectProject("")}>Open All projects</NativeButton>
      </div>
    );
  }

  return (
    <div className="crew-settings">
      <header className="crew-settings-head">
        <p className="crew-settings-subtitle">Set team roles and safety limits. Projects with custom teams keep their own settings.</p>
      </header>

      <section className="crew-scope-bar" role="region" aria-label="Settings scope">
        <div className="crew-scope-left">
          <label htmlFor={scopeSelectId} className="crew-scope-label">Applying settings for</label>
          <NativeSelect
            id={scopeSelectId}
            ariaLabel="Applying settings for"
            className="crew-scope-select"
            options={[
              { value: "", label: "All projects" },
              ...projectsList.map((project) => ({ value: project.id, label: project.name })),
            ]}
            value={isProjectScope ? selectedProject.id : ""}
            onChange={selectProject}
          />
          <StatusPill tone={scopeBadgeTone} label={scopeBadgeText} />
        </div>
        <div className="crew-scope-right">
          {reads.ready && isProjectScope && hasProjectOverride ? (
            <NativeButton
              variant="secondary"
              size="sm"
              onClick={() => {
                resetProjectToDefaults(selectedProject.id);
                setResetRevision((value) => value + 1);
              }}
            >
              Reset to global defaults
            </NativeButton>
          ) : (
            <span className="crew-scope-helper">{isProjectScope ? `Changes apply only to ${selectedProject.name}.` : "Choose a project to customize its team."}</span>
          )}
        </div>
        {reads.globalReady && !isProjectScope && <CrewSaveFeedback projectId={null} label="All projects" />}
      </section>

      {reads.failed && (
        <div role="alert" className="field-error">
          Couldn’t load Crew settings for {reads.globalReady ? selectedProject?.name : "All projects"}.{" "}
          <NativeButton variant="secondary" size="sm" onClick={() => {
            document.getElementById(scopeSelectId)?.focus();
            reads.retry();
          }}>Retry</NativeButton>
        </div>
      )}

      {!reads.failed && isProjectScope && selectedProject ? (
        <>
          {reads.ready ? (
            <CrewProjectSetupForm
              key={`${selectedProject.id}:${reads.editorKey}`}
              effectiveProjectId={selectedProject.id}
              projectName={selectedProject.name}
              embedded
              resetRevision={resetRevision}
            />
          ) : null}

          <CrewProjectsSummary
            projects={projectsList}
            profiles={projects}
            globalRoles={global.roles}
            selectedProject={selectedProject}
            onSelectProject={selectProject}
          />

          <CrewAdvancedGroup
            id="crew-advanced"
            label="Advanced"
            summary="Safety limits, lessons, and review capacity"
            onOpenChange={setAdvancedOpen}
          >
            <div className="crew-basics-list">
              <CrewAdvancedLimits
                active={advancedOpen}
                projectId={selectedProject.id}
                projectName={selectedProject.name}
                fallbackRepoId={projectsList[0]?.id}
              />
            </div>
          </CrewAdvancedGroup>
        </>
      ) : null}

      {!reads.failed && !isProjectScope ? <fieldset key={reads.editorKey} disabled={!reads.ready} style={{ display: "contents" }}>
      <div className="crew-basics-list">
        <SettingLine id="crew-default-new-thread-mode" title="Default mode for new threads"
          description="New threads start with Crew or a single model. Existing threads keep their current mode.">
          <CrewSegmented<CrewThreadMode>
            label="Default mode for new threads"
            value={global.defaultThreadMode}
            options={[{ value: "team", label: "Chief of Staff (Team)" }, { value: "solo", label: "Solo" }]}
            onChange={(next) => setGlobal({ defaultThreadMode: next })}
          />
        </SettingLine>
        <SettingLine id="crew-chief-communication" title="Chief communication"
          description="Keep Chief's steps in Activity and show only clear updates in chat. Engines without MCP automatically use Standard.">
          <CrewSegmented<ChiefCommsMode>
            label="Chief communication"
            value={global.chiefCommsMode}
            options={[{ value: "standard", label: "Standard" }, { value: "tool_only", label: "Comms only" }]}
            onChange={(next) => setGlobal({ chiefCommsMode: next })}
          />
        </SettingLine>
      </div>

      <section id="crew-default-team-template" tabIndex={-1} className="crew-block" aria-labelledby="crew-template-heading">
        <div className="crew-block-head">
          <div className="crew-block-titles">
            <h2 id="crew-template-heading" className="crew-block-title">Default team template</h2>
            <p className="crew-block-subtitle">Applies to projects using global defaults</p>
          </div>
          <div className="crew-block-actions">
            <AddCustomRoleControl
              defaultFaceStyle={global.defaultFaceStyle}
              animated={global.botAnimations !== "off"}
              onAdd={handleAddGlobalRole}
            />
          </div>
        </div>

        {selection.error && <p role="alert" className="field-error">{selection.error}</p>}
        <CrewTemplateTable
          roles={global.roles}
          providerChoices={providerChoices}
          byEngine={byEngine}
          liveModelsFor={liveModelsFor}
          onUpdateRole={handleUpdateGlobalRole}
          onRemoveRole={handleRemoveGlobalRole}
          onEditRole={setEditingRoleId}
          selectionViews={selection.views}
          selectionEfforts={selection.efforts}
          onEffortChange={handleGlobalEffortChange}
        />
        {(() => {
          const role = editingRoleId ? global.roles.find((entry) => entry.id === editingRoleId) : null;
          return role ? <PerBotEditorModal role={role} providerChoices={providerChoices} byEngine={byEngine} liveModelsFor={liveModelsFor} selectionView={selection.views[role.id]} selectionEfforts={selection.efforts} onUpdateRole={handleUpdateGlobalRole} onEffortChange={handleGlobalEffortChange} onClose={() => setEditingRoleId(null)} /> : null;
        })()}
      </section>

      <CrewProjectsSummary
        projects={projectsList}
        profiles={projects}
        globalRoles={global.roles}
        selectedProject={null}
        onSelectProject={selectProject}
      />

      <CrewAdvancedGroup
        id="crew-advanced"
        label="Advanced"
        summary="Concurrency, wake ceiling, budgets, disk space, and review capacity"
        onOpenChange={setAdvancedOpen}
      >
        <div className="crew-basics-list">
          <SettingLine id="crew-max-parallel-bots" title="Max parallel bots" description="How many bots can work at the same time in one repository.">
            <div className="crew-stepper" role="group" aria-label="Max parallel bots">
              <button type="button" className="crew-stepper-btn" aria-label="Decrease max parallel bots" disabled={global.maxParallelBots <= 1} onClick={() => setGlobalMaxParallelBots(global.maxParallelBots - 1)}>−</button>
              <span className="crew-stepper-val" aria-live="polite">{global.maxParallelBots}</span>
              <button type="button" className="crew-stepper-btn" aria-label="Increase max parallel bots" disabled={global.maxParallelBots >= 8} onClick={() => setGlobalMaxParallelBots(global.maxParallelBots + 1)}>+</button>
            </div>
          </SettingLine>

          <SettingLine id="crew-chief-wake-ceiling" title="Chief wake ceiling" description={projectsList.length > 0 ? `Automatic Chief-of-Staff wakes in a row before pausing (default ${DEFAULT_CHIEF_WAKE_CEILING} per project). Select a project above to customize.` : "Add a project to customize the chief wake ceiling."}>
            {projectsList.length === 1 ? <NativeButton variant="ghost" size="sm" onClick={() => selectProject(projectsList[0]!.id)}>Open {projectsList[0]!.name}</NativeButton> : <span className="crew-setting-desc">Default {DEFAULT_CHIEF_WAKE_CEILING} wakes</span>}
          </SettingLine>

          <SettingLine id="crew-clean-up-bot-worktrees" title="Clean up bot worktrees" description="Remove temporary worktree folders automatically after work finishes.">
            <NativeSelect
              ariaLabel="Clean up bot worktrees"
              options={WORKTREE_CLEANUP_OPTIONS}
              value={global.worktreeCleanup}
              onChange={(value) => setGlobal({ worktreeCleanup: value as WorktreeCleanup })}
            />
          </SettingLine>

          <CrewAdvancedLimits
            active={advancedOpen}
            projectId={null}
            projectName={null}
            fallbackRepoId={projectsList[0]?.id}
          />
        </div>
      </CrewAdvancedGroup>

      </fieldset> : null}

      {!reads.failed && (
        <section className="crew-global-section" aria-labelledby="crew-global-heading">
          <div className="crew-block-titles">
            <h2 id="crew-global-heading" className="crew-block-title">Global preferences</h2>
            <p className="crew-block-subtitle">Applies across all projects on this device.</p>
          </div>
          <fieldset key={`global-${reads.editorKey}`} disabled={!reads.globalReady} style={{ display: "contents" }}>
            <div className="crew-basics-list">
              <SettingLine id="crew-auto-setup-new-projects" title="Auto-setup new projects" description="Let Chief of Staff detect installed providers and propose a team for unconfigured projects.">
                <ToggleSwitch
                  className="crew-table-toggle"
                  hideLabel
                  label="Auto-setup new projects"
                  checked={global.autoSetupProjects}
                  onChange={(checked) => setGlobal({ autoSetupProjects: checked })}
                />
              </SettingLine>

              <SettingLine id="crew-bot-face-animations" title="Bot face animations" description="Always respects your system Reduced Motion setting.">
                <CrewSegmented<BotAnimMode>
                  label="Bot face animations"
                  value={global.botAnimations}
                  options={[{ value: "subtle", label: "Subtle" }, { value: "expressive", label: "Expressive" }, { value: "off", label: "Off" }]}
                  onChange={(next) => setGlobal({ botAnimations: next })}
                />
              </SettingLine>

              <SettingLine
                id="crew-default-bot-face-style"
                layout="stacked"
                title="Default bot face style"
                description="Applied to new bots and default-style faces. Customize individual bots above."
              >
                <FaceStylePicker
                  value={global.defaultFaceStyle}
                  previewRole="chief_of_staff"
                  animated={global.botAnimations !== "off"}
                  onChange={(defaultFaceStyle) => setGlobal({ defaultFaceStyle })}
                />
              </SettingLine>
            </div>
          </fieldset>
          <DeviceNotifications />
        </section>
      )}
    </div>
  );
}
