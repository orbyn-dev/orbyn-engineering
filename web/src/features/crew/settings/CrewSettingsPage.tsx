import { useCrewSettingsReads } from "./useCrewSettingsReads";
import { useEffect, useId, useMemo, useState } from "react";
import { useModelStore } from "../../../product/state/modelStore";
import { routeHref } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { LinkButton } from "../../../ui/controls";
import { NativeButton, NativeSelect, StatusPill, ToggleSwitch, type StatusPillTone } from "../../../ui/native";
import { FaceStylePicker } from "../bot-faces";
import {
  CUSTOM_BOT_ROLE_OPTIONS,
  isCoreRoleId,
  isWriterBotRole,
  type CustomBotRole,
} from "../home/botRole";
import {
  buildCustomCrewRole,
  toWireProvider,
} from "../home/crewProfileCodec";
import { continuousExecutionPolicy, effectiveChiefWakeCeiling, finiteExecutionPolicy, projectPolicyView } from "../home/execution/crewExecutionPolicy";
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
import { CrewPagesCard } from "./CrewPagesCard";
import { CrewTemplateTable } from "./CrewTemplateTable";
import {
  CrewAdvancedGroup,
  CrewContinuousConfirm,
  CrewExecutionPolicyCard,
  CrewGlobalPolicyNote,
  CrewSaveFeedback,
  CrewSegmented,
  SettingLine,
  TURN_LIMIT_OPTIONS,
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
  const [continuousConfirm, setContinuousConfirm] = useState<"policy" | "reset" | null>(null);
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
  const activeTurnLimit =
    hasProjectOverride && scopedProfile?.turnLimit
      ? scopedProfile.turnLimit
      : global.turnLimit;
  const activeWorktreeCleanup: WorktreeCleanup =
    hasProjectOverride && scopedProfile?.worktreeCleanup
      ? scopedProfile.worktreeCleanup
      : global.worktreeCleanup;
  const { policy: projectPolicy, unsupported: policyUnsupported, mode: policyMode, legacy: legacyLimits, wakeCeiling } = projectPolicyView(isProjectScope ? scopedProfile : null, activeTurnLimit);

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
    if (!selectedProject || !scopedProfile) {
      addGlobalRole(roleType);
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
    const newRole = buildCustomCrewRole(roleType, activeRoles, provider, model, effort, global.defaultFaceStyle);
    patchScopedProject({
      roles: [...activeRoles, newRole],
    });
  };

  const setMaxParallelBots = (next: number) => {
    const clamped = Math.min(8, Math.max(1, next));
    if (!selectedProject || !scopedProfile) {
      setGlobal({ maxParallelBots: clamped });
      return;
    }
    patchScopedProject({ maxParallelBots: clamped });
  };

  const turnLimits = useMemo(() => {
    const values = new Set<number>(TURN_LIMIT_OPTIONS);
    if (Number.isFinite(activeTurnLimit) && activeTurnLimit > 0) values.add(activeTurnLimit);
    return [...values].sort((a, b) => a - b);
  }, [activeTurnLimit]);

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
        <NativeButton variant="secondary" size="sm" onClick={() => (onProjectChange ?? setLocalProjectId)("")}>Open All projects</NativeButton>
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
        <p className="crew-settings-subtitle">Set default team roles and behavior for new threads, or customize individual projects.</p>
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
            onChange={(value) => {
              (onProjectChange ?? setLocalProjectId)(value);
              setContinuousConfirm(null);
            }}
          />
          <StatusPill tone={scopeBadgeTone} label={scopeBadgeText} />
        </div>
        <div className="crew-scope-right">
          {reads.ready && isProjectScope && hasProjectOverride && !policyUnsupported ? (
            <NativeButton variant="secondary" size="sm" onClick={() => (policyMode === "finite" ? setContinuousConfirm("reset") : resetProjectToDefaults(selectedProject.id))}>Reset to global defaults</NativeButton>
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
      <CrewPagesCard projectId={selectedProject?.id ?? null} />

      {!reads.failed && <fieldset key={reads.editorKey} disabled={!reads.ready} style={{ display: "contents" }}>
      {isProjectScope && selectedProject && scopedProfile ? (
        <CrewExecutionPolicyCard
          projectName={selectedProject.name}
          policy={projectPolicy}
          mode={policyMode}
          unsupported={policyUnsupported}
          legacy={legacyLimits}
          wakeCeiling={wakeCeiling}
          turnLimit={activeTurnLimit}
          turnLimitOptions={turnLimits}
          updatesHref={routeHref({ name: "settings", section: "maintenance" })}
          onFinite={() => {
            if (!policyUnsupported && policyMode !== "finite") patchScopedProject({ executionPolicy: finiteExecutionPolicy() });
          }}
          onContinuous={() => {
            if (!policyUnsupported && policyMode !== "continuous") setContinuousConfirm("policy");
          }}
          onCeilingChange={(next) => patchScopedProject({ chiefWakeCeiling: Math.max(1, Math.round(next)) })}
          onTurnLimitChange={(next) => patchScopedProject({ turnLimit: next })}
        />
      ) : !isProjectScope ? <CrewGlobalPolicyNote /> : null}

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

        <SettingLine id="crew-auto-setup-new-projects" title="Auto-setup new projects" scope={hasProjectOverride ? "Applies to all new projects" : undefined} description="Let Chief of Staff detect installed providers and propose a team when a project isn't set up yet.">
          <div className="crew-switch-wrap">
            <span className="crew-switch-label">{global.autoSetupProjects ? "On" : "Off"}</span>
            <ToggleSwitch
              className="crew-table-toggle"
              label="Auto-setup new projects"
              checked={global.autoSetupProjects}
              onChange={(checked) => setGlobal({ autoSetupProjects: checked })}
            />
          </div>
        </SettingLine>

        <SettingLine id="crew-bot-face-animations" title="Bot face animations" scope={hasProjectOverride ? "Applies to all projects" : undefined} description="Always respects your system Reduced Motion setting.">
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
          scope={hasProjectOverride ? "Applies to all projects" : undefined}
          description="Applied to new bots and default-style faces. Customize individual bots below."
        >
          <FaceStylePicker
            value={global.defaultFaceStyle}
            previewRole="chief_of_staff"
            animated={global.botAnimations !== "off"}
            onChange={(defaultFaceStyle) => setGlobal({ defaultFaceStyle })}
          />
        </SettingLine>
      </div>

      <DeviceNotifications />

      <section id="crew-default-team-template" tabIndex={-1} className="crew-block" aria-labelledby="crew-template-heading">
        <div className="crew-block-head">
          <div className="crew-block-titles">
            <h2 id="crew-template-heading" className="crew-block-title">Default team template</h2>
            <p className="crew-block-subtitle">{templateSubtitle}</p>
          </div>
          <div className="crew-block-actions">
            <NativeSelect
              className="crew-role-type-add"
              ariaLabel="New role type"
              options={CUSTOM_BOT_ROLE_OPTIONS}
              value={newRoleType}
              onChange={(value) => setNewRoleType(value as CustomBotRole)}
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
          selectionViews={selection.views}
          selectionEfforts={selection.efforts}
          onEffortChange={handleEffortChange}
        />
      </section>

      <section id="crew-per-project-teams" tabIndex={-1} className="crew-block" aria-labelledby="crew-projects-heading">
        <div className="crew-block-head">
          <div className="crew-block-titles">
            <h2 id="crew-projects-heading" className="crew-block-title">Per-project teams</h2>
            <p className="crew-block-subtitle">Global defaults vs per-project overrides</p>
          </div>
        </div>

        {projectsList.length === 0 ? (
          <div className="crew-projects-empty">No projects yet. Open a project to set up its team or customize global defaults.</div>
        ) : (
          <div className="crew-projects-list">
            {projectsList.map((project) => {
              const profile = projects[project.id];
              const setupHref = routeHref({ name: "crew", tab: "setup", repo: project.id });

              if (!profile || profile.status === "unconfigured") {
                return (
                  <div key={project.id} className="crew-project-row">
                    <div className="crew-project-info">
                      <span className="crew-project-name">{project.name}</span>
                      <StatusPill tone="waiting" label="Not set up yet" />
                    </div>
                    <div className="crew-project-cta">
                      <LinkButton tone="primary" small href={setupHref}>Set up with Chief of Staff</LinkButton>
                    </div>
                  </div>
                );
              }

              if (profile.status === "stale") {
                return (
                  <div key={project.id} className="crew-project-row">
                    <div className="crew-project-info">
                      <span className="crew-project-name">{project.name}</span>
                      <StatusPill tone="waiting" label="Needs re-check" />
                    </div>
                    <div className="crew-project-cta">
                      <LinkButton small href={setupHref}>Re-scan</LinkButton>
                    </div>
                  </div>
                );
              }

              if (profile.status === "proposed" || profile.status === "probing") {
                return (
                  <div key={project.id} className="crew-project-row">
                    <div className="crew-project-info">
                      <span className="crew-project-name">{project.name}</span>
                      <StatusPill
                        tone={profile.status === "probing" ? "working" : "waiting"}
                        label={profile.status === "probing" ? "Scanning…" : "Proposal ready"}
                      />
                    </div>
                    <div className="crew-project-cta">
                      <LinkButton tone="primary" small href={setupHref}>Review setup</LinkButton>
                    </div>
                  </div>
                );
              }

              if (profile.useGlobalDefaults) {
                const count = global.roles.filter((role) => role.enabled).length;
                return (
                  <div key={project.id} className="crew-project-row">
                    <div className="crew-project-info">
                      <span className="crew-project-name">{project.name}</span>
                      <span className="crew-project-status">Using global defaults · {count} {count === 1 ? "bot" : "bots"}</span>
                    </div>
                    <div className="crew-project-cta">
                      <LinkButton small href={setupHref}>Customize</LinkButton>
                    </div>
                  </div>
                );
              }

              const count = profile.roles.filter((role) => role.enabled).length;
              const isolated =
                profile.workMode === "isolated" ||
                profile.roles.some((role) => role.enabled && isWriterBotRole(role.role) && role.isolatedWorktree);
              return (
                <div key={project.id} className="crew-project-row">
                  <div className="crew-project-info">
                    <span className="crew-project-name">{project.name}</span>
                    <span className="crew-project-status">Custom team · {count} {count === 1 ? "bot" : "bots"}{isolated ? " · Isolated" : ""}</span>
                  </div>
                  <div className="crew-project-cta">
                    <LinkButton small href={setupHref}>Edit team</LinkButton>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </section>

      <CrewAdvancedGroup
        id="crew-advanced"
        label="Advanced"
        summary={isProjectScope ? "Concurrency, worktree cleanup, and delegation depth" : "Concurrency, turn limits, worktree cleanup, and delegation depth"}
      >
        <div className="crew-basics-list">
          <SettingLine id="crew-max-parallel-bots" title="Max parallel bots" description="How many bots can work at the same time in one repository.">
            <div className="crew-stepper" role="group" aria-label="Max parallel bots">
              <button type="button" className="crew-stepper-btn" aria-label="Decrease max parallel bots" disabled={maxParallelBots <= 1} onClick={() => setMaxParallelBots(maxParallelBots - 1)}>−</button>
              <span className="crew-stepper-val" aria-live="polite">{maxParallelBots}</span>
              <button type="button" className="crew-stepper-btn" aria-label="Increase max parallel bots" disabled={maxParallelBots >= 8} onClick={() => setMaxParallelBots(maxParallelBots + 1)}>+</button>
            </div>
          </SettingLine>

          {!isProjectScope ? (
            <SettingLine id="crew-turn-limit-per-task" title="Turn limit per task" description="Pause and ask you before a bot runs past this limit.">
              <NativeSelect
                ariaLabel="Turn limit per task"
                options={turnLimits.map((turns) => ({ value: String(turns), label: `${turns} turns` }))}
                value={String(activeTurnLimit)}
                onChange={(value) => setGlobal({ turnLimit: Number(value) })}
              />
            </SettingLine>
          ) : null}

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

          <SettingLine
            id="crew-sub-bot-delegation"
            title="Sub-bot delegation"
            description="Workers finish their assigned slice and never spawn nested teams."
          >
            <span className="crew-role-readonly">1 level (Chief of Staff only)</span>
          </SettingLine>
        </div>
      </CrewAdvancedGroup>

      </fieldset>}
      {reads.ready && continuousConfirm && selectedProject ? (
        <CrewContinuousConfirm
          turnLimit={activeTurnLimit}
          wakeCeiling={wakeCeiling}
          reset={continuousConfirm === "reset"}
          onClose={() => setContinuousConfirm(null)}
          onConfirm={async () => {
            if (continuousConfirm === "reset") resetProjectToDefaults(selectedProject.id);
            else patchScopedProject({ executionPolicy: continuousExecutionPolicy() });
          }}
        />
      ) : null}
    </div>
  );
}
