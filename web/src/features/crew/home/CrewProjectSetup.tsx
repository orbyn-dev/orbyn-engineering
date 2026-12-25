import { useCallback, useEffect, useMemo, useRef, useState, type JSX } from "react";
import { useModelStore } from "../../../product/state/modelStore";
import { navigate, routeHref, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { NarrowBack } from "../../../product/ui/states";
import { NativeButton, NativeSelect } from "../../../ui/native";
import { BotFace } from "../bot-faces";
import { CrewGoalSetup } from "./CrewGoalSetup";
import { SetupRulesCard } from "./CrewProjectSetupRules";
import { BOT_ROLE_LABELS, BOT_ROLE_RESPONSIBILITY, CUSTOM_BOT_ROLE_OPTIONS, isCoreRoleId, type HomeBotRole } from "./botRole";
import { buildCustomCrewRole, toWireProvider } from "./crewProfileCodec";
import {
  CREW_PROVIDERS,
  buildProposedProfile,
  defaultEffortForModel,
  defaultModelForProvider,
  isAuthoritativeEngineModels,
  normalizeProviderName,
  resolveConfiguredBotAvatar,
  saveTeamSetup,
  useCrewProfiles,
  type CrewRoleConfig,
  type CrewWorkMode,
  type ProjectCrewProfile,
} from "./crewProfileStore";
import { getBotSelection } from "./crewChannelApi";
import { CrewSetupRoleTable } from "./CrewSetupRoleTable";
import {
  fetchProjectProfileForRollback,
  rollbackSetupSelections,
  saveTouchedSelections,
  selectionSaveBlock,
} from "./selection/crewSelectionActions";
import { useCrewSelection } from "./selection/useCrewSelection";
import { useLegacySelectionMigration } from "./selection/useLegacySelectionMigration";
import { CrewSetupReadiness } from "./readiness/CrewSetupReadiness";
import "./crewHome.css";
import "../redesign/crewRedesign.css";
import "../redesign/crewSetup.css";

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
  const [loading, setLoading] = useState<"reading" | "failed" | "ready">("reading");
  const [readAttempt, setReadAttempt] = useState(0);
  const [saving, setSaving] = useState(false);
  const [saveFailed, setSaveFailed] = useState(false);
  const [selectionBlocked, setSelectionBlocked] = useState("");
  const [announcement, setAnnouncement] = useState("");
  const table = useRef<HTMLDivElement>(null);
  const focusRow = useRef<number | null>(null);
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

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
  const locked = loading !== "ready" || probing || saving;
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
  const initialDraft = useRef(draft);
  const roleIdsKey = useMemo(() => draft.roles.map((role) => role.id).join(","), [draft.roles]);
  const selection = useCrewSelection(effectiveProjectId, roleIdsKey, (id) =>
    getBotSelection(effectiveProjectId, id),
  );
  useLegacySelectionMigration(effectiveProjectId, draft.roles, byEngine, selection.views, selection.updateView, selection.isCurrentScope, loading === "ready" && !probing && !userEditedRef.current);
  const [newRoleType, setNewRoleType] = useState<HomeBotRole>("build");
  const hasChief = draft.roles.some((role) => role.id.toLowerCase() === "chief");
  const effectiveNewRoleType: HomeBotRole = hasChief && newRoleType === "chief" ? "build" : newRoleType;

  useEffect(() => {
    const abort = new AbortController();
    void (async () => {
      try {
        await hydrateGlobal(abort.signal, "require-fresh");
        if (abort.signal.aborted) return;
        const hydrated = await hydrateProject(effectiveProjectId, abort.signal, "require-fresh");
        if (abort.signal.aborted) return;
        // Only a confirmed absent profile can start from a new proposal. Keep stale custom roles.
        const initial = hydrated.status === "unconfigured" ? await runProbe() : hydrated;
        if (abort.signal.aborted || !initial) return;
        initialDraft.current = cloneDraft(initial);
        setDraft(initialDraft.current);
        setLoading("ready");
      } catch {
        if (!abort.signal.aborted) setLoading("failed");
      }
    })();
    return () => {
      abort.abort();
      rescanAbortRef.current?.abort();
    };
  }, [effectiveProjectId, hydrateGlobal, hydrateProject, runProbe, readAttempt]);

  // Keep an unedited non-ready draft reconciled when engine statuses / live model catalogs load.
  useEffect(() => {
    if (userEditedRef.current || probing) return;
    setDraft((current) => {
      if (current.status === "ready" || current.status === "stale") return current;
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
  const chiefAvatar = resolveConfiguredBotAvatar(global, draft, "chief_of_staff", "chief");

  const updateRole = (id: string, patch: Partial<CrewRoleConfig>) => {
    userEditedRef.current = true;
    setAnnouncement("");
    setSelectionBlocked("");
    setDraft((current) => ({
      ...current,
      roles: current.roles.map((role) =>
        role.id === id ? { ...role, ...patch } : role,
      ),
    }));
    if ("provider" in patch || "model" in patch) {
      // A new model/provider starts from its live list; the old record no longer describes it.
      const currentView = selection.views[id];
      const hadV2 = Boolean(
        currentView &&
          (currentView.record !== null || currentView.resolved.ambiguous || currentView.resolved.from_record),
      );
      selection.clearView(id);
      if (hadV2) selection.markTouched(id);
    }
  };

  const handleEffortChange = (id: string, effortId: string | null) => {
    userEditedRef.current = true;
    setAnnouncement("");
    setSelectionBlocked("");
    selection.chooseEffort(id, effortId);
  };

  useEffect(() => {
    if (focusRow.current === null) return;
    table.current?.querySelectorAll<HTMLInputElement>(".ch-role-name-input")[focusRow.current]?.focus();
    focusRow.current = null;
  }, [draft.roles]);

  const handleMissingRoles = (roles: CrewRoleConfig[], message: string) => {
    userEditedRef.current = true;
    focusRow.current = draft.roles.length;
    setDraft({ ...draft, roles: [...draft.roles, ...roles] });
    setAnnouncement(message);
  };

  const handleAddRole = (roleType: HomeBotRole) => {
    userEditedRef.current = true;
    if (roleType === "chief") setNewRoleType("build");
    setDraft((current) => {
      if (roleType === "chief") {
        // The reserved id may appear only once, even if two renders click Add role.
        if (current.roles.some((role) => role.id.toLowerCase() === "chief")) return current;
        const configured = global.roles.find((role) => role.id.toLowerCase() === "chief");
        const configuredProvider = configured?.provider.trim() ?? "";
        const provider = configuredProvider || installedProviders[0] || CREW_PROVIDERS[0]!;
        const model = configuredProvider && configured?.model.trim()
          ? configured.model.trim()
          : defaultModelForProvider(liveModelsFor(provider));
        const effort = configuredProvider ? (configured?.effort ?? "Default")
          : defaultEffortForModel(provider, model, "Default", byEngine[toWireProvider(provider)]);
        const next: CrewRoleConfig = {
          id: "chief", role: "chief", provider, model, effort,
          faceStyle: configured?.faceStyle ?? global.defaultFaceStyle,
          name: configured?.name.trim() || BOT_ROLE_LABELS.chief,
          responsibility: configured?.responsibility.trim() || BOT_ROLE_RESPONSIBILITY.chief,
          isolatedWorktree: false, enabled: true,
        };
        return { ...current, roles: [...current.roles, next] };
      }
      const provider = installedProviders[0] || CREW_PROVIDERS[0]!;
      const model = defaultModelForProvider(liveModelsFor(provider));
      const effort = defaultEffortForModel(provider, model, "Default", byEngine[toWireProvider(provider)]);
      const next = buildCustomCrewRole(roleType, current.roles, provider, model, effort, global.defaultFaceStyle);
      return { ...current, roles: [...current.roles, next] };
    });
  };

  const handleRemoveRole = (id: string) => {
    if (isCoreRoleId(id)) return;
    setAnnouncement("");
    userEditedRef.current = true;
    setDraft((current) => ({
      ...current,
      roles: current.roles.filter((role) => role.id !== id),
    }));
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
    setAnnouncement("");
    setSaveFailed(false);
    setSelectionBlocked("");
    const probed = await runProbe();
    if (probed) setDraft(cloneDraft(probed));
  };

  const handleCancel = () => {
    // A quick history return can reuse this mounted form before the route commits.
    setDraft(initialDraft.current);
    setAnnouncement("");
    setSaveFailed(false);
    setSelectionBlocked("");
    setNewRoleType("build");
    navigate({ name: "crew", tab: "team" });
  };

  const handleSave = async () => {
    if (locked) return;
    userEditedRef.current = true;
    rescanAbortRef.current?.abort();
    setSaveFailed(false);
    setSelectionBlocked("");
    // Only enabled bots can run; the backend validates only those, so a disabled bot must not
    // block the rest of the team from saving.
    const enabledRoles = draft.roles.filter((role) => role.enabled);
    const blocked = selectionSaveBlock(enabledRoles, selection, byEngine, liveModelsFor);
    if (blocked) {
      setSelectionBlocked(blocked);
      return;
    }
    setSaving(true);
    // Capture the stored profile so an unexpected selection refusal can restore the previous
    // setup instead of leaving a half-saved change.
    const previousProfile = await fetchProjectProfileForRollback(effectiveProjectId);
    const saved = await saveTeamSetup({
      ...draft,
      projectId: effectiveProjectId,
      status: "ready",
      useGlobalDefaults: false,
    });
    if (!mounted.current) return;
    if (!saved) {
      setSaving(false);
      setSaveFailed(true);
      return;
    }
    const applied: string[] = [];
    try {
      await saveTouchedSelections(
        effectiveProjectId,
        enabledRoles,
        selection,
        byEngine,
        (roleId) => applied.push(roleId),
      );
    } catch (failure) {
      const rollback = await rollbackSetupSelections(
        effectiveProjectId,
        applied,
        selection.views,
        previousProfile,
      );
      if (mounted.current) {
        const reason =
          failure instanceof Error && failure.message
            ? failure.message
            : "The selection was refused.";
        const rollbackNote =
          rollback.errors.length > 0
            ? ` Rollback also reported: ${rollback.errors.join("; ")}.`
            : "";
        setSelectionBlocked(
          `${reason} ${rollback.profileState} Fix the choice and save again.${rollbackNote}`,
        );
        setSaving(false);
      }
      return;
    }
    // Selection PUTs mirror the legacy model/effort fields on the service; re-read the profile so
    // this store reflects that mirror before returning to the team view.
    await hydrateProject(effectiveProjectId, undefined, "require-fresh").catch(() => undefined);
    if (!mounted.current) return;
    setSaving(false);
    navigate({ name: "crew", tab: "team" });
  };

  return (
    <div className="ch-root ch-setup">
      <header className="topbar ch-header">
        <div className="ch-crumbs">
          <NarrowBack />
          <a className="ch-crumb-link" href={routeHref({ name: "crew", tab: "team" })}>Crew</a>
          <span className="ch-crumb-seg">
            <span className="ch-crumb-sep" aria-hidden="true">/</span>
            <span className="ch-crumb-project">{projectName}</span>
          </span>
          <div className="ch-crumb-seg">
            <span className="ch-crumb-sep" aria-hidden="true">/</span>
            <h1 className="ch-title" data-page-title tabIndex={-1}>Team setup</h1>
          </div>
        </div>
        <div className="ch-header-actions">
          <NativeButton variant="ghost" size="sm" disabled={saving} onClick={handleCancel}>Cancel</NativeButton>
          <NativeButton variant="secondary" size="sm" disabled={locked} onClick={() => void handleRescan()}>
            {probing ? "Scanning…" : "Re-scan"}
          </NativeButton>
          <NativeButton variant="primary" size="sm" disabled={locked} busy={saving} onClick={() => void handleSave()}>
            Save team setup
          </NativeButton>
        </div>
      </header>

      <div className="ch-body">
        {(probing || draft.status === "stale" || draft.status === "proposed") && (
          <section className="ch-proposal-banner cr-proposal-banner" aria-label="Chief of Staff proposal">
            <BotFace
              role="chief_of_staff"
              faceStyle={chiefAvatar.faceStyle}
              shape={chiefAvatar.silhouetteShape}
              color={chiefAvatar.color}
              sunglasses={chiefAvatar.sunglasses}
              phaseSeed="chief"
              state={probing ? "thinking" : "idle"}
              size={24}
              halo
              animated={animated}
            />
            <span className="ch-banner-line">
              {probing
                ? `Scanning ${projectName} for repository stack, checks, and providers…`
                : draft.status === "stale"
                  ? "Review unavailable providers and models, or re-scan to replace this setup."
                  : `Chief of Staff proposal · Detected ${installedProviders.join(", ")} for ${projectName}.`}
            </span>
          </section>
        )}

        {loading === "reading" && !probing && <p role="status">Reading team setup…</p>}
        {loading === "failed" && (
          <div className="ch-partial-error" role="alert">
            <span>Couldn’t load team setup. Reload it before editing.</span>
            <NativeButton
              variant="secondary"
              size="sm"
              onClick={() => {
                setLoading("reading");
                setReadAttempt((attempt) => attempt + 1);
              }}
            >
              Retry
            </NativeButton>
          </div>
        )}
        {selectionBlocked && <p role="alert" className="field-error">{selectionBlocked}</p>}
        {saveFailed && <p role="alert" className="field-error">Couldn’t save team setup. Review your changes and try again.</p>}

        <fieldset className="ch-setup-fields" disabled={locked}>
          <section
            className="ch-section-card ch-setup-roles cr-setup-card"
            aria-label="Role mapping"
          >
            <div className="ch-section-head">
              <h2>Team roles</h2>
              <div className="ch-role-add">
                <NativeSelect
                  ariaLabel="New role type"
                  className="ch-role-type-add"
                  options={hasChief ? CUSTOM_BOT_ROLE_OPTIONS : [{ value: "chief", label: BOT_ROLE_LABELS.chief }, ...CUSTOM_BOT_ROLE_OPTIONS]}
                  value={effectiveNewRoleType}
                  disabled={locked}
                  onChange={(value) => setNewRoleType(value as HomeBotRole)}
                />
                <NativeButton variant="ghost" size="sm" onClick={() => handleAddRole(effectiveNewRoleType)}>
                  + Add role
                </NativeButton>
              </div>
            </div>
            <CrewGoalSetup
              draft={draft}
              engines={engines}
              disabled={locked}
              onAdd={handleMissingRoles}
              announcement={announcement}
            />
            <CrewSetupReadiness providers={draft.roles.filter((role) => role.enabled).map((role) => role.provider)} />
            <div className="ch-setup-table" ref={table}>
              <CrewSetupRoleTable
                roles={draft.roles}
                providerOptions={providerOptions}
                byEngine={byEngine}
                animated={animated}
                liveModelsFor={liveModelsFor}
                onUpdateRole={updateRole}
                onRemoveRole={handleRemoveRole}
                selectionViews={selection.views}
                selectionEfforts={selection.efforts}
                onEffortChange={handleEffortChange}
              />
            </div>
          </section>

          <SetupRulesCard
            draft={draft}
            onWorkMode={setWorkMode}
            onStepParallelBots={stepParallelBots}
            onAddCheck={addCheck}
            onRemoveCheck={removeCheck}
          />
        </fieldset>
      </div>
    </div>
  );
}
