import { useCrewSettingsReads } from "./useCrewSettingsReads";
import { useEffect, useId, useMemo, useState } from "react";
import type { ChiefCommsMode } from "../../../generated/ChiefCommsMode";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { NativeButton, NativeSelect, StatusPill, ToggleSwitch, type StatusPillTone } from "../../../ui/native";
import {
  BotFaceStyleButton,
  FaceStylePicker,
  normalizeBotSilhouette,
  resolveBotColor,
  type BotFaceShape,
  type BotFaceStyle,
} from "../bot-faces";
import {
  CUSTOM_BOT_ROLE_OPTIONS,
  isCoreRoleId,
  toCanonicalBotRole,
  type CustomBotRole,
} from "../home/botRole";
import {
  buildCustomCrewRole,
  toWireProvider,
} from "../home/crewProfileCodec";
import { DEFAULT_CHIEF_WAKE_CEILING, effectiveChiefWakeCeiling, projectPolicyView } from "../home/execution/crewExecutionPolicy";
import { loadBotSelection, saveBotSelection } from "../home/selection/crewSelectionActions";
import { selectionPreflightError } from "../home/selection/crewSelection";
import { useCrewSelection } from "../home/selection/useCrewSelection";
import { useLegacySelectionMigration } from "../home/selection/useLegacySelectionMigration";
import {
  CREW_PROVIDERS,
  defaultEffortForModel,
  defaultModelForProvider,
  isAuthoritativeEngineModels,
  normalizeProviderName,
  useCrewProfiles,
  type BotAnimMode,
  type CrewRoleConfig,
  type CrewThreadMode,
  type ProjectCrewProfile,
  type WorktreeCleanup,
} from "../home/crewProfileStore";
import { DeviceNotifications } from "../notify/DeviceNotifications";
import { CrewAdvancedLimits } from "./CrewAdvancedLimits";
import { CrewTemplateTable } from "./CrewTemplateTable";
import { PerBotEditorModal } from "./PerBotEditorModal";
import {
  CrewAdvancedGroup,
  CrewProjectsSummary,
  CrewSaveFeedback,
  CrewSegmented,
  SettingLine,
  WORKTREE_CLEANUP_OPTIONS,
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
  const getProjectProfile = useCrewProfiles((state) => state.getProjectProfile);
  const saveProjectProfile = useCrewProfiles((state) => state.saveProjectProfile);
  const resetProjectToDefaults = useCrewProfiles((state) => state.resetProjectToDefaults);

  const projectsList = useMemo(() => (rawProjects ?? []).filter((project) => !project.library && !project.scratch), [rawProjects]);
  const [localProjectId, setLocalProjectId] = useState("");
  const [newRoleType, setNewRoleType] = useState<CustomBotRole>("build");
  const [newRoleFace, setNewRoleFace] = useState<{
    face_shape?: BotFaceShape;
    face_color?: string;
    faceStyle?: BotFaceStyle;
  } | null>(null);
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [editingRoleId, setEditingRoleId] = useState<string | null>(null);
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
  const scopedProfile = isProjectScope ? (storedProjectProfile ?? getProjectProfile(selectedProject.id)) : null;
  const hasProjectOverride = Boolean(storedProjectProfile && !storedProjectProfile.useGlobalDefaults);
  const activeRoles = hasProjectOverride && scopedProfile ? scopedProfile.roles : global.roles;
  // Global defaults use the global default-roster selection scope; a project override uses the
  // project's bot selection routes.
  const selectionScope = !isProjectScope || !hasProjectOverride ? "global" : selectedProject?.id ?? "global";
  const activeRoleIdsKey = useMemo(() => activeRoles.map((role) => role.id).join(","), [activeRoles]);
  const selection = useCrewSelection(selectionScope, activeRoleIdsKey, (id) =>
    loadBotSelection(selectionScope, id),
  );
  useLegacySelectionMigration(
    selectionScope,
    activeRoles,
    byEngine,
    selection.views,
    selection.updateView,
    selection.isCurrentScope,
    reads.ready && !unavailable,
  );
  const maxParallelBots = hasProjectOverride && scopedProfile ? scopedProfile.maxParallelBots : global.maxParallelBots;
  const activeDefaultThreadMode: CrewThreadMode =
    hasProjectOverride && scopedProfile?.defaultThreadMode
      ? scopedProfile.defaultThreadMode
      : global.defaultThreadMode;
  const modeOverridden = hasProjectOverride && scopedProfile?.defaultThreadMode != null;
  const modeScope = selectedProject
    ? `${selectedProject.name} · ${activeDefaultThreadMode === "team" ? "Team" : "Solo"} · ${modeOverridden ? "Project override" : "Inherited"}`
    : undefined;
  const activeChiefCommsMode: ChiefCommsMode =
    hasProjectOverride && scopedProfile?.chiefCommsMode ? scopedProfile.chiefCommsMode : global.chiefCommsMode;
  const commsOverridden = hasProjectOverride && scopedProfile?.chiefCommsMode != null;
  const globalCommsLabel = global.chiefCommsMode === "tool_only" ? "Comms only" : "Standard";
  const commsScope = selectedProject
    ? `${selectedProject.name} · ${activeChiefCommsMode === "tool_only" ? "Comms only" : "Standard"} · ${commsOverridden ? "Project override" : `Inherited (${globalCommsLabel})`}`
    : undefined;
  const activeTurnLimit =
    hasProjectOverride && scopedProfile?.turnLimit
      ? scopedProfile.turnLimit
      : global.turnLimit;
  const activeWorktreeCleanup: WorktreeCleanup =
    hasProjectOverride && scopedProfile?.worktreeCleanup
      ? scopedProfile.worktreeCleanup
      : global.worktreeCleanup;
  const { legacyCeiling, wakeCeiling } = projectPolicyView(isProjectScope ? scopedProfile : null, activeTurnLimit);

  const selectProject = (value: string) => {
    (onProjectChange ?? setLocalProjectId)(value);
  };

  const patchScopedProject = (patch: Partial<ProjectCrewProfile>) => {
    if (!selectedProject || !scopedProfile) return;
    // A legacy project has no pinned separate ceiling yet: the first save pins the ceiling that
    // was effective before this edit, so a later turn-limit change cannot move it silently.
    const pinnedCeiling = scopedProfile.chiefWakeCeiling ?? effectiveChiefWakeCeiling(
      { chiefWakeCeiling: null, turnLimit: activeTurnLimit },
      activeTurnLimit,
    );
    saveProjectProfile(selectedProject.id, {
      ...scopedProfile,
      roles: activeRoles,
      maxParallelBots,
      defaultThreadMode: hasProjectOverride ? scopedProfile.defaultThreadMode : null,
      chiefCommsMode: hasProjectOverride ? (scopedProfile.chiefCommsMode ?? null) : null,
      turnLimit: activeTurnLimit,
      worktreeCleanup: activeWorktreeCleanup,
      chiefWakeCeiling: pinnedCeiling,
      ...patch,
      status: scopedProfile.status === "unconfigured" ? "ready" : scopedProfile.status,
      useGlobalDefaults: false,
    });
  };

  const handleRemoveRole = (id: string) => {
    if (isCoreRoleId(id)) return;
    if (!selectedProject || !scopedProfile) { removeGlobalRole(id); return; }
    patchScopedProject({
      roles: activeRoles.filter((role) => role.id !== id),
    });
  };

  const handleUpdateRole = (id: string, patch: Partial<CrewRoleConfig>) => {
    selection.setError("");
    if ("provider" in patch || "model" in patch) selection.clearView(id);
    if (!selectedProject || !scopedProfile) {
      updateGlobalRole(id, patch);
      return;
    }
    patchScopedProject({
      roles: activeRoles.map((role) => (role.id === id ? { ...role, ...patch } : role)),
    });
  };

  const handleEffortChange = async (id: string, effortId: string | null) => {
    const role = activeRoles.find((candidate) => candidate.id === id);
    if (!role) return;
    selection.setError("");
    const view = selection.views[id];
    const scope = selectionScope;
    const preflight = selectionPreflightError(role, view, { [id]: effortId }, byEngine);
    if (preflight) {
      selection.setError(preflight);
      return;
    }
    selection.chooseEffort(id, effortId);
    let updated;
    try {
      updated = await saveBotSelection(scope, id, role, view, effortId ?? undefined);
    } catch (error) {
      if (selection.isCurrentScope(scope)) {
        selection.clearEffort(id);
        selection.setError(
          error instanceof Error
            ? error.message
            : "Couldn’t save that effort. Choose an offered value and try again.",
        );
      }
      return;
    }
    selection.updateView(scope, id, updated);
    // The PUT mirrored the legacy role fields on the service; read the scope again instead of
    // writing a second local copy in parallel with the record.
    reads.refresh(scope === "global" ? null : scope);
  };

  const handleAddRole = (roleType: CustomBotRole) => {
    const initialSavedFace =
      newRoleFace?.face_shape && newRoleFace?.face_color
        ? { face_shape: newRoleFace.face_shape, face_color: newRoleFace.face_color }
        : undefined;
    const initialStyle = newRoleFace?.faceStyle ?? global.defaultFaceStyle;
    if (!selectedProject || !scopedProfile) {
      addGlobalRole(
        roleType,
        initialSavedFace || newRoleFace?.faceStyle
          ? { faceStyle: initialStyle, savedFace: initialSavedFace }
          : undefined,
      );
      setNewRoleFace(null);
      return;
    }
    const provider = providerChoices[0] ?? "Claude SDK";
    const model = defaultModelForProvider(liveModelsFor(provider));
    const effort = defaultEffortForModel(
      provider,
      model,
      "Default",
      byEngine[toWireProvider(provider)],
    );
    const newRole = buildCustomCrewRole(
      roleType,
      activeRoles,
      provider,
      model,
      effort,
      initialStyle,
      initialSavedFace,
    );
    patchScopedProject({
      roles: [...activeRoles, newRole],
    });
    setNewRoleFace(null);
  };

  const setMaxParallelBots = (next: number) => {
    const clamped = Math.min(8, Math.max(1, next));
    if (!selectedProject || !scopedProfile) {
      setGlobal({ maxParallelBots: clamped });
      return;
    }
    patchScopedProject({ maxParallelBots: clamped });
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
  const templateSubtitle = !isProjectScope
    ? "Applies to projects using global defaults"
    : hasProjectOverride
      ? `Custom team for ${selectedProject.name}`
      : `Using global defaults for ${selectedProject.name}`;

  return (
    <div className="crew-settings">
      <header className="crew-settings-head">
        <p className="crew-settings-subtitle">Configure team roles and safety limits globally or per project.</p>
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
            <NativeButton variant="secondary" size="sm" onClick={() => resetProjectToDefaults(selectedProject.id)}>Reset to global defaults</NativeButton>
          ) : (
            <span className="crew-scope-helper">{isProjectScope ? `Saved for ${selectedProject?.name ?? ""} only` : "Choose a specific project to edit a per-project override"}</span>
          )}
        </div>
        {reads.globalReady && <CrewSaveFeedback projectId={null} label="All projects" />}
        {reads.ready && selectedProject ? <CrewSaveFeedback projectId={selectedProject.id} label={selectedProject.name} /> : null}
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

      {!reads.failed && <fieldset key={reads.editorKey} disabled={!reads.ready} style={{ display: "contents" }}>
      <div className="crew-basics-list">
        <SettingLine id="crew-default-new-thread-mode" title="Default mode for new threads" scope={modeScope}
          description="New threads start with Crew or a single model. Existing threads keep their current mode.">
          {modeOverridden ? <NativeButton variant="ghost" size="sm" onClick={() => patchScopedProject({ defaultThreadMode: null })}>Use inherited value</NativeButton> : null}
          <CrewSegmented<CrewThreadMode>
            label="Default mode for new threads"
            value={activeDefaultThreadMode}
            options={[{ value: "team", label: "Chief of Staff (Team)" }, { value: "solo", label: "Solo" }]}
            onChange={(next) =>
              isProjectScope
                ? patchScopedProject({ defaultThreadMode: next })
                : setGlobal({ defaultThreadMode: next })
            }
          />
        </SettingLine>
        <SettingLine id="crew-chief-communication" title="Chief communication" scope={commsScope}
          description="Keep Chief's steps in Activity and show only clear updates in chat. Engines without MCP automatically use Standard.">
          {commsOverridden ? (
            <NativeButton variant="ghost" size="sm" onClick={() => patchScopedProject({ chiefCommsMode: null })}>
              Inherit ({globalCommsLabel})
            </NativeButton>
          ) : null}
          <CrewSegmented<ChiefCommsMode>
            label="Chief communication"
            value={activeChiefCommsMode}
            options={[{ value: "standard", label: "Standard" }, { value: "tool_only", label: "Comms only" }]}
            onChange={(next) => (isProjectScope ? patchScopedProject({ chiefCommsMode: next }) : setGlobal({ chiefCommsMode: next }))}
          />
        </SettingLine>
      </div>

      <section id="crew-default-team-template" tabIndex={-1} className="crew-block" aria-labelledby="crew-template-heading">
        <div className="crew-block-head">
          <div className="crew-block-titles">
            <h2 id="crew-template-heading" className="crew-block-title">Default team template</h2>
            <p className="crew-block-subtitle">{templateSubtitle}</p>
          </div>
          <div className="crew-block-actions">
            {(() => {
              const newRoleCanonical = toCanonicalBotRole(newRoleType);
              const newRoleColor = resolveBotColor(newRoleFace?.face_color, newRoleCanonical);
              return (
                <BotFaceStyleButton
                  role={newRoleCanonical}
                  value={newRoleFace?.faceStyle ?? global.defaultFaceStyle}
                  shape={normalizeBotSilhouette(newRoleFace?.face_shape, newRoleCanonical)}
                  color={newRoleColor.id ?? newRoleColor.bg}
                  botName="New role"
                  ariaLabel="Customize avatar for new role"
                  size={24}
                  animated={global.botAnimations !== "off"}
                  onChange={(faceStyle) => setNewRoleFace((prev) => ({ ...prev, faceStyle }))}
                  onAvatarChange={({ face_shape, face_color, faceStyle }) =>
                    setNewRoleFace({ face_shape, face_color, faceStyle })
                  }
                />
              );
            })()}
            <NativeSelect
              className="crew-role-type-add"
              ariaLabel="New role type"
              options={CUSTOM_BOT_ROLE_OPTIONS}
              value={newRoleType}
              onChange={(value) => {
                setNewRoleType(value as CustomBotRole);
                setNewRoleFace(null);
              }}
            />
            <NativeButton variant="secondary" size="sm" onClick={() => handleAddRole(newRoleType)}>+ Add custom role</NativeButton>
          </div>
        </div>

        {selection.error && <p role="alert" className="field-error">{selection.error}</p>}
        <CrewTemplateTable
          roles={activeRoles}
          providerChoices={providerChoices}
          byEngine={byEngine}
          liveModelsFor={liveModelsFor}
          onUpdateRole={handleUpdateRole}
          onRemoveRole={handleRemoveRole}
          onEditRole={setEditingRoleId}
          selectionViews={selection.views}
          selectionEfforts={selection.efforts}
          onEffortChange={handleEffortChange}
        />
        {(() => {
          const role = editingRoleId ? activeRoles.find((entry) => entry.id === editingRoleId) : null;
          return role ? <PerBotEditorModal role={role} providerChoices={providerChoices} byEngine={byEngine} liveModelsFor={liveModelsFor} selectionView={selection.views[role.id]} selectionEfforts={selection.efforts} onUpdateRole={handleUpdateRole} onEffortChange={handleEffortChange} onClose={() => setEditingRoleId(null)} /> : null;
        })()}
      </section>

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
        summary={isProjectScope ? "Concurrency, wake ceiling, worktrees, safety limits, lessons, and review capacity" : "Concurrency, wake ceiling, budgets, disk space, and review capacity"}
        onOpenChange={setAdvancedOpen}
      >
        <div className="crew-basics-list">
          <SettingLine id="crew-max-parallel-bots" title="Max parallel bots" description="How many bots can work at the same time in one repository.">
            <div className="crew-stepper" role="group" aria-label="Max parallel bots">
              <button type="button" className="crew-stepper-btn" aria-label="Decrease max parallel bots" disabled={maxParallelBots <= 1} onClick={() => setMaxParallelBots(maxParallelBots - 1)}>−</button>
              <span className="crew-stepper-val" aria-live="polite">{maxParallelBots}</span>
              <button type="button" className="crew-stepper-btn" aria-label="Increase max parallel bots" disabled={maxParallelBots >= 8} onClick={() => setMaxParallelBots(maxParallelBots + 1)}>+</button>
            </div>
          </SettingLine>

          {isProjectScope && selectedProject && scopedProfile ? (
            <SettingLine
              id="crew-chief-wake-ceiling"
              title="Chief wake ceiling"
              description={
                legacyCeiling
                  ? `Automatic Chief-of-Staff wakes in a row before pausing (kept at ${wakeCeiling} until you save).`
                  : "Automatic Chief-of-Staff wakes in a row before pausing."
              }
            >
              <div className="crew-policy-field">
                <div className="crew-stepper" role="group" aria-label="Chief wake ceiling">
                  <button
                    type="button"
                    className="crew-stepper-btn"
                    aria-label="Decrease Chief wake ceiling"
                    disabled={wakeCeiling <= 1}
                    onClick={() => patchScopedProject({ chiefWakeCeiling: Math.max(1, wakeCeiling - 1) })}
                  >
                    −
                  </button>
                  <span className="crew-stepper-val" aria-live="polite">{wakeCeiling}</span>
                  <button
                    type="button"
                    className="crew-stepper-btn"
                    aria-label="Increase Chief wake ceiling"
                    onClick={() => patchScopedProject({ chiefWakeCeiling: wakeCeiling + 1 })}
                  >
                    +
                  </button>
                </div>
                <span className="crew-policy-unit">wakes</span>
              </div>
            </SettingLine>
          ) : (
            <SettingLine id="crew-chief-wake-ceiling" title="Chief wake ceiling" description={projectsList.length > 0 ? `Automatic Chief-of-Staff wakes in a row before pausing (default ${DEFAULT_CHIEF_WAKE_CEILING} per project). Select a project above to customize.` : "Add a project to customize the chief wake ceiling."}>
              {projectsList.length === 1 ? <NativeButton variant="ghost" size="sm" onClick={() => selectProject(projectsList[0]!.id)}>Open {projectsList[0]!.name}</NativeButton> : <span className="crew-setting-desc">Default {DEFAULT_CHIEF_WAKE_CEILING} wakes</span>}
            </SettingLine>
          )}

          <SettingLine id="crew-clean-up-bot-worktrees" title="Clean up bot worktrees" description="Remove temporary worktree folders automatically after work finishes.">
            <NativeSelect
              ariaLabel="Clean up bot worktrees"
              options={WORKTREE_CLEANUP_OPTIONS}
              value={activeWorktreeCleanup}
              onChange={(value) => {
                const next = value as WorktreeCleanup;
                if (isProjectScope) patchScopedProject({ worktreeCleanup: next });
                else setGlobal({ worktreeCleanup: next });
              }}
            />
          </SettingLine>

          <CrewAdvancedLimits
            active={advancedOpen}
            projectId={selectedProject?.id ?? null}
            projectName={selectedProject?.name ?? null}
            fallbackRepoId={projectsList[0]?.id}
          />
        </div>
      </CrewAdvancedGroup>

      </fieldset>}

      {!reads.failed && (
        <section className="crew-global-section" aria-labelledby="crew-global-heading">
          <div className="crew-block-titles">
            <h2 id="crew-global-heading" className="crew-block-title">Global preferences</h2>
            <p className="crew-block-subtitle">Applies across all projects on this device.</p>
          </div>
          <fieldset key={`global-${reads.editorKey}`} disabled={!reads.globalReady} style={{ display: "contents" }}>
            <div className="crew-basics-list">
              <SettingLine id="crew-auto-setup-new-projects" title="Auto-setup new projects" description="Let Chief of Staff detect installed providers and propose a team for unconfigured projects.">
                <div className="crew-switch-wrap">
                  <span className="crew-switch-label">{global.autoSetupProjects ? "On" : "Off"}</span>
                  <ToggleSwitch
                    className="crew-table-toggle"
                    hideLabel
                    label="Auto-setup new projects"
                    checked={global.autoSetupProjects}
                    onChange={(checked) => setGlobal({ autoSetupProjects: checked })}
                  />
                </div>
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
