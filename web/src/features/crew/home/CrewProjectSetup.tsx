import { X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { useModelStore } from "../../../product/state/modelStore";
import { navigate, routeHref, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { BotFace } from "../bot-faces";
import { toCanonicalBotRole, type HomeBotRole as BotRole } from "./botRole";
import { toWireProvider } from "./crewProfileCodec";
import {
  CREW_PROVIDERS,
  DEFAULT_CREW_MODEL,
  buildProposedProfile,
  defaultEffortForModel,
  defaultModelForProvider,
  effortOptionsForModel,
  isAuthoritativeEngineModels,
  isDefaultCrewModel,
  modelOptionsForProvider,
  normalizeProviderName,
  useCrewProfiles,
  type CrewEffort,
  type CrewRoleConfig,
  type CrewWorkMode,
  type ProjectCrewProfile,
} from "./crewProfileStore";
import "./crewHome.css";

const ROLE_CYCLE: readonly BotRole[] = ["build", "review", "research", "chief"];

export function CrewProjectSetup({
  projectId: propProjectId,
}: {
  projectId?: string;
} = {}): JSX.Element {
  const route = useRoute();
  const routeProjectId = route.name === "crew" ? route.repo : undefined;

  const visibleProjects = useVisibleProjects();
  const rawProjects = useWorkspace((state) => state.projects.data);
  const projects = useMemo(
    () =>
      visibleProjects ??
      rawProjects?.filter((project) => !project.library && !project.scratch) ??
      [],
    [visibleProjects, rawProjects],
  );

  const requestedId = propProjectId ?? routeProjectId;
  const matchedProject =
    (requestedId
      ? projects.find((project) => project.id === requestedId)
      : undefined) ??
    projects.find((project) => project.is_git) ??
    projects[0];

  const effectiveProjectId = matchedProject?.id ?? requestedId ?? "default";
  const projectName = matchedProject?.name ?? requestedId ?? "Project";

  return (
    <CrewProjectSetupForm
      key={effectiveProjectId}
      effectiveProjectId={effectiveProjectId}
      projectName={projectName}
    />
  );
}

function CrewProjectSetupForm({
  effectiveProjectId,
  projectName,
}: {
  effectiveProjectId: string;
  projectName: string;
}): JSX.Element {
  const engines = useWorkspace((state) => state.engines.data);
  const byEngine = useModelStore((state) => state.byEngine);
  const loadModels = useModelStore((state) => state.load);
  const global = useCrewProfiles((state) => state.global);
  const storedProject = useCrewProfiles(
    (state) => state.projects[effectiveProjectId],
  );
  const saveProjectProfile = useCrewProfiles((state) => state.saveProjectProfile);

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

  const [draft, setDraft] = useState<ProjectCrewProfile>(() => {
    if (storedProject && storedProject.status === "ready") {
      return {
        ...storedProject,
        checks: [...storedProject.checks],
        roles: storedProject.roles.map((role) => ({ ...role })),
      };
    }
    return buildProposedProfile(
      effectiveProjectId,
      storedProject,
      global,
      engines ?? undefined,
      byEngine,
    );
  });
  const [addingCheck, setAddingCheck] = useState(false);
  const [checkDraft, setCheckDraft] = useState("");
  const workModeRef = useRef<HTMLDivElement>(null);

  const installedProviders = useMemo(() => {
    const detected = (engines ?? [])
      .filter((engine) => engine.installed)
      .map((engine) => normalizeProviderName(engine));
    const unique = [...new Set(detected)];
    return unique.length > 0 ? unique : [...CREW_PROVIDERS.slice(0, 3)];
  }, [engines]);

  const providerOptions = useMemo(() => {
    const merged = new Set<string>([...installedProviders, ...CREW_PROVIDERS]);
    for (const role of draft.roles) merged.add(role.provider);
    return [...merged];
  }, [installedProviders, draft.roles]);

  const uiAnimations = useUi((state) => state.botAnimations);
  const animated = uiAnimations && global.botAnimations !== "off";

  const updateRole = (id: string, patch: Partial<CrewRoleConfig>) => {
    setDraft((current) => ({
      ...current,
      roles: current.roles.map((role) =>
        role.id === id ? { ...role, ...patch } : role,
      ),
    }));
  };

  const handleAddRole = () => {
    setDraft((current) => {
      const index = current.roles.length + 1;
      const botRole = ROLE_CYCLE[(index - 1) % ROLE_CYCLE.length] ?? "build";
      const provider = installedProviders[0] ?? "Claude SDK";
      const model = defaultModelForProvider(liveModelsFor(provider));
      const next: CrewRoleConfig = {
        id: `role-${Date.now()}-${index}`,
        role: botRole,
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
        isolatedWorktree: botRole === "build",
        enabled: true,
      };
      return {
        ...current,
        roles: [...current.roles, next],
      };
    });
  };

  const handleProviderChange = (role: CrewRoleConfig, provider: string) => {
    const nextModel = defaultModelForProvider(liveModelsFor(provider));
    const nextEffort = defaultEffortForModel(
      provider,
      nextModel,
      role.effort,
      byEngine[toWireProvider(provider)],
    );
    updateRole(role.id, { provider, model: nextModel, effort: nextEffort });
  };

  const setWorkMode = (workMode: CrewWorkMode) => {
    setDraft((current) => ({ ...current, workMode }));
  };

  const onWorkModeKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (
      event.key !== "ArrowLeft" &&
      event.key !== "ArrowRight" &&
      event.key !== "ArrowUp" &&
      event.key !== "ArrowDown"
    ) {
      return;
    }
    event.preventDefault();
    const next: CrewWorkMode =
      draft.workMode === "isolated" ? "parallel" : "isolated";
    setWorkMode(next);
    requestAnimationFrame(() => {
      workModeRef.current
        ?.querySelector<HTMLElement>(`[data-mode="${next}"]`)
        ?.focus();
    });
  };

  const stepParallelBots = (delta: number) => {
    setDraft((current) => ({
      ...current,
      maxParallelBots: Math.min(8, Math.max(1, current.maxParallelBots + delta)),
    }));
  };

  const removeCheck = (command: string) => {
    setDraft((current) => ({
      ...current,
      checks: current.checks.filter((item) => item !== command),
    }));
  };

  const submitCheck = () => {
    const trimmed = checkDraft.trim();
    if (trimmed && !draft.checks.includes(trimmed)) {
      setDraft((current) => ({
        ...current,
        checks: [...current.checks, trimmed],
      }));
    }
    setCheckDraft("");
    setAddingCheck(false);
  };

  const handleRescan = () => {
    const proposed = buildProposedProfile(
      effectiveProjectId,
      draft,
      global,
      engines ?? undefined,
      byEngine,
    );
    setDraft(proposed);
  };

  const handleSave = () => {
    saveProjectProfile(effectiveProjectId, {
      ...draft,
      projectId: effectiveProjectId,
      status: "ready",
      useGlobalDefaults: false,
    });
    navigate({ name: "crew", tab: "team" });
  };

  return (
    <div className="ch-root">
      <header className="topbar ch-header">
        <div className="ch-crumbs">
          <a
            className="ch-crumb-link"
            href={routeHref({ name: "crew", tab: "team" })}
          >
            Crew
          </a>
          <span className="ch-crumb-sep" aria-hidden="true">
            /
          </span>
          <span>{projectName}</span>
          <span className="ch-crumb-sep" aria-hidden="true">
            /
          </span>
          <span>Team setup</span>
        </div>
        <div className="ch-header-actions">
          <Button
            tone="quiet"
            small
            onClick={() => navigate({ name: "crew", tab: "team" })}
          >
            Cancel
          </Button>
        </div>
      </header>

      <div className="ch-body">
        <section
          className="ch-proposal-banner"
          aria-label="Chief of Staff proposal"
        >
          <BotFace
            role="chief_of_staff"
            state="thinking"
            size={28}
            halo
            animated={animated}
          />
          <div className="ch-banner-copy">
            <strong>Chief of Staff proposal</strong>
            <span>
              Detected {installedProviders.join(", ")} on this device. Review
              the suggested roles for {projectName}.
            </span>
          </div>
          <div className="ch-banner-actions">
            <Button tone="secondary" small onClick={handleRescan}>
              Re-scan
            </Button>
            <Button tone="primary" small onClick={handleSave}>
              Save team setup
            </Button>
          </div>
        </section>

        <section className="ch-section-card" aria-label="Role mapping">
          <div className="ch-section-head">
            <h2>Team roles</h2>
            <Button tone="quiet" small onClick={handleAddRole}>
              + Add role
            </Button>
          </div>
          <table className="ch-role-table">
            <thead>
              <tr>
                <th scope="col">Role</th>
                <th scope="col">Responsibility</th>
                <th scope="col">Provider</th>
                <th scope="col">Model</th>
                <th scope="col">Effort</th>
              </tr>
            </thead>
            <tbody>
              {draft.roles.map((role) => {
                const engineEntry = byEngine[toWireProvider(role.provider)];
                const modelOptions = modelOptionsForProvider(
                  role.provider,
                  role.model,
                  liveModelsFor(role.provider),
                );
                const selectedModel = isDefaultCrewModel(role.model)
                  ? DEFAULT_CREW_MODEL
                  : role.model.trim();
                const effortOptions = effortOptionsForModel(
                  role.provider,
                  selectedModel,
                  role.effort,
                  engineEntry,
                );
                return (
                  <tr key={role.id}>
                    <td>
                      <div className="ch-role-cell">
                        <BotFace
                          role={toCanonicalBotRole(role.role)}
                          state="idle"
                          size={28}
                          halo
                          animated={animated}
                        />
                        <b>{role.name}</b>
                      </div>
                    </td>
                    <td>{role.responsibility}</td>
                    <td>
                      <select
                        aria-label={`${role.name} provider`}
                        className="ch-role-select"
                        value={role.provider}
                        onChange={(event) =>
                          handleProviderChange(role, event.target.value)
                        }
                      >
                        {providerOptions.map((provider) => (
                          <option key={provider} value={provider}>
                            {provider}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td>
                      <select
                        aria-label={`${role.name} model`}
                        className="ch-role-select"
                        value={selectedModel}
                        onChange={(event) => {
                          const nextModel = event.target.value;
                          const nextEffort = defaultEffortForModel(
                            role.provider,
                            nextModel,
                            role.effort,
                            engineEntry,
                          );
                          updateRole(role.id, { model: nextModel, effort: nextEffort });
                        }}
                      >
                        {modelOptions.map((opt) => (
                          <option key={opt.value} value={opt.value}>
                            {opt.label}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td>
                      <select
                        aria-label={`${role.name} effort`}
                        className="ch-role-select"
                        value={role.effort}
                        title={
                          effortOptions.length === 1 && role.effort === "Default"
                            ? "Uses the model's default reasoning effort"
                            : undefined
                        }
                        onChange={(event) =>
                          updateRole(role.id, {
                            effort: event.target.value as CrewEffort,
                          })
                        }
                      >
                        {effortOptions.map((opt) => (
                          <option key={opt.value} value={opt.value}>
                            {opt.label}
                          </option>
                        ))}
                      </select>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </section>

        <section className="ch-section-card" aria-label="Workspace rules">
          <div className="ch-rules-list">
            <div className="ch-rule-row">
              <div className="ch-rule-copy">
                <b>Work mode</b>
                <small>
                  Keep each bot in its own worktree or share one checkout
                </small>
              </div>
              <div
                ref={workModeRef}
                className="segmented"
                role="radiogroup"
                aria-label="Work mode"
                onKeyDown={onWorkModeKeyDown}
              >
                <button
                  type="button"
                  role="radio"
                  data-mode="isolated"
                  aria-checked={draft.workMode === "isolated"}
                  tabIndex={draft.workMode === "isolated" ? 0 : -1}
                  onClick={() => setWorkMode("isolated")}
                >
                  Isolated
                </button>
                <button
                  type="button"
                  role="radio"
                  data-mode="parallel"
                  aria-checked={draft.workMode === "parallel"}
                  tabIndex={draft.workMode === "parallel" ? 0 : -1}
                  onClick={() => setWorkMode("parallel")}
                >
                  Parallel
                </button>
              </div>
            </div>

            <div className="ch-rule-row">
              <div className="ch-rule-copy">
                <b>Max parallel bots</b>
                <small>Concurrent workers allowed in this repository</small>
              </div>
              <div className="ch-stepper" role="group" aria-label="Max parallel bots">
                <button
                  type="button"
                  className="ch-stepper-btn"
                  aria-label="Decrease max parallel bots"
                  disabled={draft.maxParallelBots <= 1}
                  onClick={() => stepParallelBots(-1)}
                >
                  −
                </button>
                <span className="ch-stepper-val">{draft.maxParallelBots}</span>
                <button
                  type="button"
                  className="ch-stepper-btn"
                  aria-label="Increase max parallel bots"
                  disabled={draft.maxParallelBots >= 8}
                  onClick={() => stepParallelBots(1)}
                >
                  +
                </button>
              </div>
            </div>

            <div className="ch-rule-row">
              <div className="ch-rule-copy">
                <b>Checks before closing</b>
                <small>Commands bots must pass before finishing</small>
              </div>
              <div className="ch-checks-wrap">
                {draft.checks.map((check) => (
                  <span key={check} className="ch-check-pill">
                    <span>{check}</span>
                    <button
                      type="button"
                      className="ch-check-remove"
                      aria-label={`Remove ${check}`}
                      onClick={() => removeCheck(check)}
                    >
                      <X size={12} aria-hidden="true" />
                    </button>
                  </span>
                ))}
                {addingCheck ? (
                  <form
                    className="ch-check-form"
                    onSubmit={(event) => {
                      event.preventDefault();
                      submitCheck();
                    }}
                  >
                    <input
                      type="text"
                      className="ch-check-input"
                      aria-label="New check command"
                      placeholder="e.g. npm run lint"
                      value={checkDraft}
                      onChange={(event) => setCheckDraft(event.target.value)}
                      onKeyDown={(event) => {
                        if (event.key === "Escape") {
                          setCheckDraft("");
                          setAddingCheck(false);
                        }
                      }}
                      autoFocus
                    />
                    <Button type="submit" tone="secondary" small>
                      Add
                    </Button>
                  </form>
                ) : (
                  <Button
                    tone="quiet"
                    small
                    onClick={() => setAddingCheck(true)}
                  >
                    + Add check
                  </Button>
                )}
              </div>
            </div>
          </div>
        </section>
      </div>
    </div>
  );
}
