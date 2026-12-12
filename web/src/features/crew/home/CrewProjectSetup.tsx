import { useCallback, useEffect, useMemo, useRef, useState, type JSX } from "react";
import { useModelStore } from "../../../product/state/modelStore";
import { navigate, routeHref, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { BotFace } from "../bot-faces";
import { SetupRulesCard } from "./CrewProjectSetupRules";
import {
  CUSTOM_BOT_ROLE_OPTIONS,
  isCoreRoleId,
  type CustomBotRole,
} from "./botRole";
import { buildCustomCrewRole, toWireProvider } from "./crewProfileCodec";
import {
  CREW_PROVIDERS,
  buildProposedProfile,
  defaultEffortForModel,
  defaultModelForProvider,
  isAuthoritativeEngineModels,
  normalizeProviderName,
  useCrewProfiles,
  type CrewRoleConfig,
  type CrewWorkMode,
  type ProjectCrewProfile,
} from "./crewProfileStore";
import { CrewSetupRoleTable } from "./CrewSetupRoleTable";
import "./crewHome.css";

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
  const probeSeqRef = useRef(0);
  const rescanAbortRef = useRef<AbortController | null>(null);
  const runProbe = useCallback(async (): Promise<ProjectCrewProfile | null> => {
    // One probe at a time: a newer scan aborts the one in flight, and only the newest
    // result may replace the draft or clear the scanning state.
    const seq = ++probeSeqRef.current;
    rescanAbortRef.current?.abort();
    const abort = new AbortController();
    rescanAbortRef.current = abort;
    setProbing(true);
    try {
      const probed = await probeProject(
        effectiveProjectId,
        enginesRef.current ?? undefined,
        byEngineRef.current,
        abort.signal,
      );
      if (abort.signal.aborted || seq !== probeSeqRef.current) return null;
      return probed;
    } finally {
      if (seq === probeSeqRef.current) setProbing(false);
    }
  }, [effectiveProjectId, probeProject]);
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
  const [newRoleType, setNewRoleType] = useState<CustomBotRole>("build");

  useEffect(() => {
    const abort = new AbortController();
    void (async () => {
      await hydrateGlobal(abort.signal);
      if (abort.signal.aborted) return;
      const hydrated = await hydrateProject(effectiveProjectId, abort.signal);
      if (abort.signal.aborted || userEditedRef.current) return;
      if (hydrated.status === "unconfigured" || hydrated.status === "stale") {
        const probed = await runProbe();
        if (!abort.signal.aborted && probed && !userEditedRef.current) {
          setDraft(cloneDraft(probed));
        }
        return;
      }
      setDraft(cloneDraft(hydrated));
    })();
    return () => {
      abort.abort();
      rescanAbortRef.current?.abort();
    };
  }, [effectiveProjectId, hydrateGlobal, hydrateProject, runProbe]);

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

  const handleAddRole = (roleType: CustomBotRole) => {
    userEditedRef.current = true;
    setDraft((current) => {
      const provider = installedProviders[0] ?? "Claude SDK";
      const model = defaultModelForProvider(liveModelsFor(provider));
      const effort = defaultEffortForModel(
        provider,
        model,
        "Default",
        byEngine[toWireProvider(provider)],
      );
      const next = buildCustomCrewRole(roleType, current.roles, provider, model, effort);
      return {
        ...current,
        roles: [...current.roles, next],
      };
    });
  };

  const handleRemoveRole = (id: string) => {
    if (isCoreRoleId(id)) return;
    userEditedRef.current = true;
    setDraft((current) => ({
      ...current,
      roles: current.roles.filter((role) => role.id !== id),
    }));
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

  useEffect(() => () => rescanAbortRef.current?.abort(), []);

  const handleRescan = async () => {
    userEditedRef.current = false;
    const probed = await runProbe();
    if (probed) setDraft(cloneDraft(probed));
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
            <Button tone="primary" small disabled={probing} onClick={handleSave}>
              Save team setup
            </Button>
          </div>
        </section>

        <section className="ch-section-card" aria-label="Role mapping">
          <div className="ch-section-head">
            <h2>Team roles</h2>
            <div className="ch-role-add">
              <select
                aria-label="New role type"
                className="ch-role-type-add"
                value={newRoleType}
                onChange={(event) => setNewRoleType(event.target.value as CustomBotRole)}
              >
                {CUSTOM_BOT_ROLE_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </select>
              <Button tone="quiet" small onClick={() => handleAddRole(newRoleType)}>
                + Add role
              </Button>
            </div>
          </div>
          <CrewSetupRoleTable
            roles={draft.roles}
            providerOptions={providerOptions}
            byEngine={byEngine}
            animated={animated}
            liveModelsFor={liveModelsFor}
            onProviderChange={handleProviderChange}
            onUpdateRole={updateRole}
            onRemoveRole={handleRemoveRole}
          />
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
