import { useEffect, useMemo, useRef, useState, type JSX } from "react";
import { useModelStore } from "../../../product/state/modelStore";
import { navigate, routeHref, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { BotFace } from "../bot-faces";
import { SetupRulesCard } from "./CrewProjectSetupRules";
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

function cloneDraft(profile: ProjectCrewProfile): ProjectCrewProfile {
  return {
    ...profile,
    checks: [...profile.checks],
    roles: profile.roles.map((role) => ({ ...role })),
    ...(profile.staleReasons ? { staleReasons: [...profile.staleReasons] } : {}),
  };
}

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
  const hydrateGlobal = useCrewProfiles((state) => state.hydrateGlobal);
  const hydrateProject = useCrewProfiles((state) => state.hydrateProject);
  const probeProject = useCrewProfiles((state) => state.probeProject);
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

  const userEditedRef = useRef(false);
  const enginesRef = useRef(engines);
  const byEngineRef = useRef(byEngine);
  const globalRef = useRef(global);
  enginesRef.current = engines;
  byEngineRef.current = byEngine;
  globalRef.current = global;

  const [probing, setProbing] = useState(false);
  const [draft, setDraft] = useState<ProjectCrewProfile>(() => {
    if (storedProject && storedProject.status === "ready") {
      return cloneDraft(storedProject);
    }
    return buildProposedProfile(
      effectiveProjectId,
      storedProject,
      global,
      engines ?? undefined,
      byEngine,
    );
  });

  useEffect(() => {
    const abort = new AbortController();
    void (async () => {
      await hydrateGlobal(abort.signal);
      if (abort.signal.aborted) return;
      const hydrated = await hydrateProject(effectiveProjectId, abort.signal);
      if (abort.signal.aborted || userEditedRef.current) return;
      if (hydrated.status === "unconfigured" || hydrated.status === "stale") {
        setProbing(true);
        try {
          const probed = await probeProject(
            effectiveProjectId,
            enginesRef.current ?? undefined,
            byEngineRef.current,
            abort.signal,
          );
          if (!abort.signal.aborted && !userEditedRef.current) {
            setDraft(cloneDraft(probed));
          }
        } finally {
          if (!abort.signal.aborted) setProbing(false);
        }
        return;
      }
      setDraft(cloneDraft(hydrated));
    })();
    return () => abort.abort();
  }, [effectiveProjectId, hydrateGlobal, hydrateProject, probeProject]);

  // Keep an unedited non-ready draft reconciled when engine statuses / live model catalogs load.
  useEffect(() => {
    if (userEditedRef.current || probing) return;
    setDraft((current) => {
      if (current.status === "ready") return current;
      const reconciled = buildProposedProfile(
        effectiveProjectId,
        current,
        globalRef.current,
        engines ?? undefined,
        byEngine,
      );
      return {
        ...reconciled,
        status: current.status,
        checks: [...current.checks],
      };
    });
  }, [effectiveProjectId, engines, byEngine, probing]);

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
    userEditedRef.current = true;
    setDraft((current) => ({
      ...current,
      roles: current.roles.map((role) =>
        role.id === id ? { ...role, ...patch } : role,
      ),
    }));
  };

  const handleAddRole = () => {
    userEditedRef.current = true;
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
    userEditedRef.current = true;
    setDraft((current) => ({ ...current, workMode }));
  };

  const stepParallelBots = (delta: number) => {
    userEditedRef.current = true;
    setDraft((current) => ({
      ...current,
      maxParallelBots: Math.min(8, Math.max(1, current.maxParallelBots + delta)),
    }));
  };

  const removeCheck = (command: string) => {
    userEditedRef.current = true;
    setDraft((current) => ({
      ...current,
      checks: current.checks.filter((item) => item !== command),
    }));
  };

  const addCheck = (command: string) => {
    userEditedRef.current = true;
    setDraft((current) => ({
      ...current,
      checks: current.checks.includes(command) ? current.checks : [...current.checks, command],
    }));
  };

  const rescanAbortRef = useRef<AbortController | null>(null);
  useEffect(() => () => rescanAbortRef.current?.abort(), []);

  const handleRescan = async () => {
    rescanAbortRef.current?.abort();
    const abort = new AbortController();
    rescanAbortRef.current = abort;
    userEditedRef.current = false;
    setProbing(true);
    try {
      const probed = await probeProject(
        effectiveProjectId,
        engines ?? undefined,
        byEngine,
        abort.signal,
      );
      if (!abort.signal.aborted) {
        setDraft(cloneDraft(probed));
      }
    } finally {
      if (!abort.signal.aborted) setProbing(false);
    }
  };

  const handleSave = () => {
    rescanAbortRef.current?.abort();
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
              {probing
                ? `Scanning ${projectName} for repository stack, checks, and providers…`
                : `Detected ${installedProviders.join(", ")} on this device. Review the suggested roles for ${projectName}.`}
            </span>
          </div>
          <div className="ch-banner-actions">
            <Button
              tone="secondary"
              small
              disabled={probing}
              onClick={() => void handleRescan()}
            >
              {probing ? "Scanning…" : "Re-scan"}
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

        <SetupRulesCard
          draft={draft}
          onWorkMode={setWorkMode}
          onStepParallelBots={stepParallelBots}
          onAddCheck={addCheck}
          onRemoveCheck={removeCheck}
        />
      </div>
    </div>
  );
}
