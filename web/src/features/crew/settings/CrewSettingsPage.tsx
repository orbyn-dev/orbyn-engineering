import { ChevronRight, Lock } from "lucide-react";
import { type KeyboardEvent, type ReactNode, useEffect, useId, useMemo, useRef, useState } from "react";
import { useModelStore } from "../../../product/state/modelStore";
import { routeHref } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, LinkButton } from "../../../ui/controls";
import { CrewDiskFloor } from "../autopilot/approvals/CrewDiskFloor";
import { BacktestEntry, EscapesEntry } from "../autopilot/approvals/CrewEntries";
import { CapacityEntry } from "../capacity/live/CapacityEntry";
import { OracleEntry } from "../oracle/live/OracleEntry";
import { BotFace } from "../bot-faces";
import { toCanonicalBotRole } from "../home/botRole";
import { toWireProvider } from "../home/crewProfileCodec";
import {
  CREW_PROVIDERS,
  DEFAULT_CREW_MODEL,
  defaultEffortForModel,
  defaultModelForProvider,
  effortOptionsForModel,
  isAuthoritativeEngineModels,
  isDefaultCrewModel,
  modelOptionsForProvider,
  normalizeProviderName,
  useCrewProfiles,
  type BotAnimMode,
  type CrewEffort,
  type CrewRoleConfig,
  type CrewThreadMode,
  type WorktreeCleanup,
} from "../home/crewProfileStore";
import "./crewSettings.css";

const TURN_LIMIT_OPTIONS = [12, 24, 40, 60] as const;

function SettingLine({ id, title, description, children }: { id?: string; title: string; description: string; children: ReactNode }) {
  return (
    <div id={id} tabIndex={id ? -1 : undefined} className="crew-setting-row">
      <div className="crew-setting-text">
        <span className="crew-setting-title">{title}</span>
        <span className="crew-setting-desc">{description}</span>
      </div>
      <div className="crew-setting-control">{children}</div>
    </div>
  );
}

function CrewSegmented<T extends string>({ label, value, options, onChange }: { label: string; value: T; options: readonly { value: T; label: string }[]; onChange(value: T): void }) {
  const listRef = useRef<HTMLDivElement>(null);
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    event.preventDefault();
    const currentIndex = Math.max(0, options.findIndex((option) => option.value === value));
    const nextOption = options[(currentIndex + step + options.length) % options.length];
    if (!nextOption || nextOption.value === value) return;
    onChange(nextOption.value);
    requestAnimationFrame(() => listRef.current?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus());
  };

  return (
    <div ref={listRef} className="crew-segmented" role="tablist" aria-label={label} onKeyDown={onKeyDown}>
      {options.map((option, index) => {
        const selected = option.value === value;
        return (
          <button key={option.value} type="button" role="tab" aria-selected={selected} tabIndex={selected || (index === 0 && !options.some((entry) => entry.value === value)) ? 0 : -1} onClick={() => onChange(option.value)}>
            {option.label}
          </button>
        );
      })}
    </div>
  );
}

function CrewAdvancedGroup({ id, label, summary, defaultOpen = false, children }: { id: string; label: string; summary: string; defaultOpen?: boolean; children: ReactNode }) {
  const bodyId = useId();
  const summaryId = useId();
  const [open, setOpen] = useState(defaultOpen);
  const rootRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    const node = rootRef.current;
    if (!node) return;
    const onReveal = () => setOpen(true);
    node.addEventListener("reveal-setting", onReveal);
    return () => node.removeEventListener("reveal-setting", onReveal);
  }, []);

  return (
    <section ref={rootRef} className="crew-adv" id={id}>
      <button type="button" className="crew-adv-toggle" aria-label={label} aria-describedby={summaryId} aria-expanded={open} aria-controls={bodyId} onClick={() => setOpen((was) => !was)}>
        <ChevronRight size={14} aria-hidden className="crew-adv-chevron" data-open={open || undefined} />
        <span className="crew-adv-label">{label}</span>
        <span id={summaryId} className="crew-adv-summary">{summary}</span>
      </button>
      <div id={bodyId} className="crew-adv-body" hidden={!open}>
        {children}
      </div>
    </section>
  );
}

export function CrewSettingsPage() {
  const scopeSelectId = useId();
  const rawProjects = useWorkspace((state) => state.projects.data);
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
  const hydrateGlobal = useCrewProfiles((state) => state.hydrateGlobal);
  const hydrateProject = useCrewProfiles((state) => state.hydrateProject);
  const setGlobal = useCrewProfiles((state) => state.setGlobal);
  const updateGlobalRole = useCrewProfiles((state) => state.updateGlobalRole);
  const addGlobalRole = useCrewProfiles((state) => state.addGlobalRole);
  const getProjectProfile = useCrewProfiles((state) => state.getProjectProfile);
  const saveProjectProfile = useCrewProfiles((state) => state.saveProjectProfile);
  const resetProjectToDefaults = useCrewProfiles((state) => state.resetProjectToDefaults);

  const projectsList = useMemo(() => (rawProjects ?? []).filter((project) => !project.library && !project.scratch), [rawProjects]);
  const [selectedProjectId, setSelectedProjectId] = useState("");
  const selectedProject = useMemo(() => projectsList.find((project) => project.id === selectedProjectId) ?? null, [projectsList, selectedProjectId]);
  const isProjectScope = selectedProject !== null;
  const projectIdsKey = useMemo(() => projectsList.map((project) => project.id).join(","), [projectsList]);

  useEffect(() => {
    const abort = new AbortController();
    void hydrateGlobal(abort.signal);
    return () => abort.abort();
  }, [hydrateGlobal]);

  useEffect(() => {
    const ids = projectIdsKey ? projectIdsKey.split(",") : [];
    if (ids.length === 0) return;
    const abort = new AbortController();
    for (const id of ids) {
      void hydrateProject(id, abort.signal);
    }
    return () => abort.abort();
  }, [projectIdsKey, hydrateProject]);

  useEffect(() => {
    if (!selectedProjectId) return;
    const abort = new AbortController();
    void hydrateProject(selectedProjectId, abort.signal);
    return () => abort.abort();
  }, [selectedProjectId, hydrateProject]);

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
  const maxParallelBots = hasProjectOverride && scopedProfile ? scopedProfile.maxParallelBots : global.maxParallelBots;

  const handleUpdateRole = (id: string, patch: Partial<CrewRoleConfig>) => {
    if (!selectedProject || !scopedProfile) {
      updateGlobalRole(id, patch);
      return;
    }
    saveProjectProfile(selectedProject.id, {
      ...scopedProfile,
      status: scopedProfile.status === "unconfigured" ? "ready" : scopedProfile.status,
      useGlobalDefaults: false,
      roles: activeRoles.map((role) => (role.id === id ? { ...role, ...patch } : role)),
    });
  };

  const handleAddRole = () => {
    if (!selectedProject || !scopedProfile) {
      addGlobalRole();
      return;
    }
    const index = activeRoles.length + 1;
    const provider = providerChoices[0] ?? "Claude SDK";
    const model = defaultModelForProvider(liveModelsFor(provider));
    const newRole: CrewRoleConfig = {
      id: `role-${Date.now()}-${index}`,
      role: "build",
      name: `Specialist ${index}`,
      responsibility: "Handles focused project tasks",
      provider,
      model,
      effort: defaultEffortForModel(
        provider,
        model,
        "Default",
        byEngine[toWireProvider(provider)],
      ),
      isolatedWorktree: true,
      enabled: true,
    };
    saveProjectProfile(selectedProject.id, {
      ...scopedProfile,
      status: scopedProfile.status === "unconfigured" ? "ready" : scopedProfile.status,
      useGlobalDefaults: false,
      roles: [...activeRoles, newRole],
    });
  };

  const setMaxParallelBots = (next: number) => {
    const clamped = Math.min(8, Math.max(1, next));
    if (!selectedProject || !scopedProfile) {
      setGlobal({ maxParallelBots: clamped });
      return;
    }
    saveProjectProfile(selectedProject.id, {
      ...scopedProfile,
      status: scopedProfile.status === "unconfigured" ? "ready" : scopedProfile.status,
      useGlobalDefaults: false,
      maxParallelBots: clamped,
    });
  };

  const turnLimits = useMemo(() => {
    const values = new Set<number>(TURN_LIMIT_OPTIONS);
    if (Number.isFinite(global.turnLimit) && global.turnLimit > 0) values.add(global.turnLimit);
    return [...values].sort((a, b) => a - b);
  }, [global.turnLimit]);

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
          <select id={scopeSelectId} className="crew-scope-select" value={isProjectScope ? selectedProject.id : ""} onChange={(event) => setSelectedProjectId(event.target.value)}>
            <option value="">All projects</option>
            {projectsList.map((project) => <option key={project.id} value={project.id}>{project.name}</option>)}
          </select>
          <span className="crew-scope-badge" data-override={hasProjectOverride || undefined}>{scopeBadgeText}</span>
        </div>
        <div className="crew-scope-right">
          {isProjectScope && hasProjectOverride ? (
            <Button small onClick={() => resetProjectToDefaults(selectedProject.id)}>Reset to global defaults</Button>
          ) : (
            <span className="crew-scope-helper">Choose a specific project to edit a per-project override</span>
          )}
        </div>
      </section>

      <div className="crew-basics-list">
        <SettingLine id="crew-default-new-thread-mode" title="Default new thread mode" description="Start every new thread with your project team, or chat with a single model.">
          <CrewSegmented<CrewThreadMode>
            label="Default new thread mode"
            value={global.defaultThreadMode}
            options={[{ value: "team", label: "Chief of Staff (Team)" }, { value: "solo", label: "Solo" }]}
            onChange={(next) => setGlobal({ defaultThreadMode: next })}
          />
        </SettingLine>

        <SettingLine id="crew-auto-setup-new-projects" title="Auto-setup new projects" description="Let Chief of Staff detect installed providers and propose a team when a project isn't set up yet.">
          <div className="crew-switch-wrap">
            <span className="crew-switch-label">{global.autoSetupProjects ? "On" : "Off"}</span>
            <input type="checkbox" role="switch" aria-label="Auto-setup new projects" checked={global.autoSetupProjects} onChange={(event) => setGlobal({ autoSetupProjects: event.target.checked })} />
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
      </div>

      <section id="crew-default-team-template" tabIndex={-1} className="crew-block" aria-labelledby="crew-template-heading">
        <div className="crew-block-head">
          <div className="crew-block-titles">
            <h2 id="crew-template-heading" className="crew-block-title">Default team template</h2>
            <p className="crew-block-subtitle">{templateSubtitle}</p>
          </div>
          <Button small onClick={handleAddRole}>+ Add custom role</Button>
        </div>

        <div className="crew-template-table" role="table" aria-label="Default team template">
          <div className="crew-template-row crew-template-head" role="row">
            <span role="columnheader">Role</span>
            <span role="columnheader">Provider</span>
            <span role="columnheader">Model</span>
            <span role="columnheader">Effort</span>
            <span role="columnheader" data-align="center">Isolated</span>
            <span role="columnheader" data-align="end">Enabled</span>
          </div>

          {activeRoles.map((roleEntry) => {
            const roleLabel = roleEntry.name || roleEntry.role;
            const providerOptions = providerChoices.includes(roleEntry.provider) ? providerChoices : [roleEntry.provider, ...providerChoices];
            const engineEntry = byEngine[toWireProvider(roleEntry.provider)];
            const modelOptions = modelOptionsForProvider(
              roleEntry.provider,
              roleEntry.model,
              liveModelsFor(roleEntry.provider),
            );
            const selectedModel = isDefaultCrewModel(roleEntry.model) ? DEFAULT_CREW_MODEL : roleEntry.model.trim();
            const effortOptions = effortOptionsForModel(
              roleEntry.provider,
              selectedModel,
              roleEntry.effort,
              engineEntry,
            );
            const isBuilder = roleEntry.role === "build";

            return (
              <div key={roleEntry.id} className="crew-template-row" role="row">
                <div className="crew-template-cell" role="cell" data-label="Role">
                  <div className="crew-role-cell">
                    <BotFace role={toCanonicalBotRole(roleEntry.role)} size={24} halo animated={false} />
                    <span className="crew-role-dot" data-role={roleEntry.role} aria-hidden />
                    <input type="text" className="crew-role-name-input" aria-label={`Role name for ${roleLabel}`} value={roleEntry.name} onChange={(event) => handleUpdateRole(roleEntry.id, { name: event.target.value })} />
                  </div>
                </div>

                <div className="crew-template-cell" role="cell" data-label="Provider">
                  <select
                    className="crew-table-select"
                    aria-label={`Provider for ${roleLabel}`}
                    value={roleEntry.provider}
                    onChange={(event) => {
                      const nextProvider = event.target.value;
                      const nextModel = defaultModelForProvider(liveModelsFor(nextProvider));
                      const nextEffort = defaultEffortForModel(
                        nextProvider,
                        nextModel,
                        roleEntry.effort,
                        byEngine[toWireProvider(nextProvider)],
                      );
                      handleUpdateRole(roleEntry.id, { provider: nextProvider, model: nextModel, effort: nextEffort });
                    }}
                  >
                    {providerOptions.map((provider) => <option key={provider} value={provider}>{provider}</option>)}
                  </select>
                </div>

                <div className="crew-template-cell" role="cell" data-label="Model">
                  <select
                    className="crew-table-select"
                    aria-label={`Model for ${roleLabel}`}
                    value={selectedModel}
                    onChange={(event) => {
                      const nextModel = event.target.value;
                      const nextEffort = defaultEffortForModel(
                        roleEntry.provider,
                        nextModel,
                        roleEntry.effort,
                        engineEntry,
                      );
                      handleUpdateRole(roleEntry.id, { model: nextModel, effort: nextEffort });
                    }}
                  >
                    {modelOptions.map((opt) => <option key={opt.value} value={opt.value}>{opt.label}</option>)}
                  </select>
                </div>

                <div className="crew-template-cell" role="cell" data-label="Effort">
                  <select
                    className="crew-table-select"
                    aria-label={`Effort for ${roleLabel}`}
                    value={roleEntry.effort}
                    title={
                      effortOptions.length === 1 && roleEntry.effort === "Default"
                        ? "Uses the model's default reasoning effort"
                        : undefined
                    }
                    onChange={(event) => handleUpdateRole(roleEntry.id, { effort: event.target.value as CrewEffort })}
                  >
                    {effortOptions.map((opt) => <option key={opt.value} value={opt.value}>{opt.label}</option>)}
                  </select>
                </div>

                <div className="crew-template-cell" role="cell" data-align="center" data-label="Isolated worktree">
                  {isBuilder ? (
                    <input type="checkbox" role="switch" aria-label={`Isolated worktree for ${roleLabel}`} checked={roleEntry.isolatedWorktree} onChange={(event) => handleUpdateRole(roleEntry.id, { isolatedWorktree: event.target.checked })} />
                  ) : (
                    <span className="crew-role-readonly">Read-only</span>
                  )}
                </div>

                <div className="crew-template-cell" role="cell" data-align="end" data-label="Enabled">
                  <input type="checkbox" role="switch" aria-label={`Enable ${roleLabel}`} checked={roleEntry.enabled} onChange={(event) => handleUpdateRole(roleEntry.id, { enabled: event.target.checked })} />
                </div>
              </div>
            );
          })}
        </div>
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
                      <span className="crew-status-pill" data-tone="warn">Not set up yet</span>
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
                      <span className="crew-status-pill" data-tone="warn">Needs re-check</span>
                    </div>
                    <div className="crew-project-cta">
                      <LinkButton small href={setupHref}>Re-probe</LinkButton>
                    </div>
                  </div>
                );
              }

              if (profile.status === "proposed" || profile.status === "probing") {
                return (
                  <div key={project.id} className="crew-project-row">
                    <div className="crew-project-info">
                      <span className="crew-project-name">{project.name}</span>
                      <span className="crew-status-pill" data-tone="warn">
                        {profile.status === "probing" ? "Scanning…" : "Proposal ready"}
                      </span>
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
              const isolated = profile.workMode === "isolated" || profile.roles.some((role) => role.enabled && role.role === "build" && role.isolatedWorktree);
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

      <CrewAdvancedGroup id="crew-advanced" label="Advanced" summary="Concurrency, turn limits, worktree cleanup, and delegation depth">
        <div className="crew-basics-list">
          <SettingLine id="crew-max-parallel-bots" title="Max parallel bots" description="How many bots can work at the same time in one repository.">
            <div className="crew-stepper" role="group" aria-label="Max parallel bots">
              <button type="button" className="crew-stepper-btn" aria-label="Decrease max parallel bots" disabled={maxParallelBots <= 1} onClick={() => setMaxParallelBots(maxParallelBots - 1)}>−</button>
              <span className="crew-stepper-val" aria-live="polite">{maxParallelBots}</span>
              <button type="button" className="crew-stepper-btn" aria-label="Increase max parallel bots" disabled={maxParallelBots >= 8} onClick={() => setMaxParallelBots(maxParallelBots + 1)}>+</button>
            </div>
          </SettingLine>

          <SettingLine id="crew-turn-limit-per-task" title="Turn limit per task" description="Pause and ask you before a bot runs past this limit.">
            <select aria-label="Turn limit per task" value={String(global.turnLimit)} onChange={(event) => setGlobal({ turnLimit: Number(event.target.value) })}>
              {turnLimits.map((turns) => <option key={turns} value={String(turns)}>{turns} turns</option>)}
            </select>
          </SettingLine>

          <SettingLine id="crew-clean-up-bot-worktrees" title="Clean up bot worktrees" description="Remove temporary worktree folders automatically after work finishes.">
            <select aria-label="Clean up bot worktrees" value={global.worktreeCleanup} onChange={(event) => setGlobal({ worktreeCleanup: event.target.value as WorktreeCleanup })}>
              <option value="on_archive">When thread is archived</option>
              <option value="on_complete">When task finishes</option>
              <option value="manual">Manually</option>
            </select>
          </SettingLine>

          <SettingLine id="crew-sub-bot-delegation" title="Sub-bot delegation" description="Workers finish their assigned slice and never spawn nested teams.">
            <span className="crew-lock-badge">
              <Lock size={12} aria-hidden />
              <span>1 level (Chief of Staff only)</span>
            </span>
          </SettingLine>
        </div>

        <CrewDiskFloor />
        <CapacityEntry />
        <EscapesEntry />
        <OracleEntry />
        <BacktestEntry />
      </CrewAdvancedGroup>
    </div>
  );
}
