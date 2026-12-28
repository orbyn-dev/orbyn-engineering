import { useCallback, useEffect, useMemo, useRef, useState, type JSX } from "react";
import type { ChiefCommsMode } from "../../../generated/ChiefCommsMode";
import { useModelStore } from "../../../product/state/modelStore";
import { navigate, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { NativeButton, NativeSelect } from "../../../ui/native";
import { CrewGoalSetup } from "./CrewGoalSetup";
import {
  CrewProjectSetupHeader,
  CrewSetupProposalBanner,
  CrewSetupStatusAlerts,
  cloneSetupDraft as cloneDraft,
  withInheritedGlobalDefaults,
} from "./setup/CrewProjectSetupHeader";
import { SetupRulesCard } from "./CrewProjectSetupRules";
import { BOT_ROLE_LABELS, BOT_ROLE_RESPONSIBILITY, CUSTOM_BOT_ROLE_OPTIONS, isCoreRoleId, type HomeBotRole } from "./botRole";
import { buildCustomCrewRole, toWireProvider } from "./crewProfileCodec";
import { effectiveChiefWakeCeiling } from "./execution/crewExecutionPolicy";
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
  type CrewThreadMode,
  type CrewWorkMode,
  type ProjectCrewProfile,
  type WorktreeCleanup,
} from "./crewProfileStore";
import { getBotSelection } from "./crewChannelApi";
import { CrewSetupRoleTable } from "./CrewSetupRoleTable";
import { reviewerOnlyBlockedReason } from "./picker/crewModelPickerModel";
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

export function CrewProjectSetupForm({
  effectiveProjectId,
  projectName,
  embedded = false,
  resetRevision = 0,
  onSaved,
}: {
  effectiveProjectId: string;
  projectName: string;
  embedded?: boolean;
  resetRevision?: number;
  onSaved?: () => void;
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
  const [savedNotice, setSavedNotice] = useState(false);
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
        if (!embedded) {
          await hydrateGlobal(abort.signal, "require-fresh");
          if (abort.signal.aborted) return;
        }
        const cached = embedded ? useCrewProfiles.getState().projects[effectiveProjectId] : undefined;
        const hydrated = cached ?? (await hydrateProject(effectiveProjectId, abort.signal, "require-fresh"));
        if (abort.signal.aborted) return;
        const initial =
          hydrated.status === "unconfigured" && !embedded
            ? await runProbe()
            : hydrated.useGlobalDefaults
              ? withInheritedGlobalDefaults(hydrated, useCrewProfiles.getState().global)
              : hydrated;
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
  }, [effectiveProjectId, embedded, hydrateGlobal, hydrateProject, runProbe, readAttempt]);

  const appliedResetRef = useRef(resetRevision);
  useEffect(() => {
    if (resetRevision === appliedResetRef.current) return;
    appliedResetRef.current = resetRevision;
    const base = useCrewProfiles.getState().projects[effectiveProjectId] ?? initialDraft.current;
    const resetProfile = cloneDraft(
      withInheritedGlobalDefaults({ ...base, useGlobalDefaults: true }, useCrewProfiles.getState().global),
    );
    userEditedRef.current = false;
    initialDraft.current = resetProfile;
    setDraft(resetProfile);
    setSavedNotice(false);
    setSaveFailed(false);
    setSelectionBlocked("");
    setAnnouncement("");
    for (const role of resetProfile.roles) selection.clearEffort(role.id);
  }, [resetRevision, effectiveProjectId, selection]);

  // Keep an unedited non-ready draft reconciled when engine statuses / live model catalogs load.
  useEffect(() => {
    if (userEditedRef.current || probing) return;
    setDraft((current) => {
      if (embedded && current.useGlobalDefaults) return current;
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
  }, [effectiveProjectId, embedded, engines, byEngine, probing]);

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

  const addRoleBtnRef = useRef<HTMLButtonElement>(null);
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
    setDraft((current) => ({ ...current, roles: current.roles.filter((role) => role.id !== id) }));
  };

  const patchDraft = (update: (current: ProjectCrewProfile) => ProjectCrewProfile) => {
    userEditedRef.current = true;
    setSavedNotice(false);
    setDraft(update);
  };
  const setWorkMode = (workMode: CrewWorkMode) => patchDraft((c) => ({ ...c, workMode }));
  const stepParallelBots = (delta: number) =>
    patchDraft((c) => ({ ...c, maxParallelBots: Math.min(8, Math.max(1, c.maxParallelBots + delta)) }));
  const removeCheck = (command: string) =>
    patchDraft((c) => ({ ...c, checks: c.checks.filter((item) => item !== command) }));
  const addCheck = (command: string) =>
    patchDraft((c) => ({ ...c, checks: c.checks.includes(command) ? c.checks : [...c.checks, command] }));
  const setDefaultThreadMode = (defaultThreadMode: CrewThreadMode | null) =>
    patchDraft((c) => ({ ...c, defaultThreadMode }));
  const setChiefCommsMode = (chiefCommsMode: ChiefCommsMode | null) =>
    patchDraft((c) => ({ ...c, chiefCommsMode }));
  const setChiefWakeCeiling = (chiefWakeCeiling: number) =>
    patchDraft((c) => ({ ...c, chiefWakeCeiling: Math.max(1, chiefWakeCeiling) }));
  const setWorktreeCleanup = (worktreeCleanup: WorktreeCleanup) =>
    patchDraft((c) => ({ ...c, worktreeCleanup }));

  useEffect(() => () => rescanAbortRef.current?.abort(), []);

  const handleRescan = async () => {
    userEditedRef.current = false;
    setAnnouncement("");
    setSavedNotice(false);
    setSaveFailed(false);
    setSelectionBlocked("");
    const probed = await runProbe();
    if (probed) setDraft(cloneDraft(probed));
  };

  const handleCancel = () => {
    // A quick history return can reuse this mounted form before the route commits.
    userEditedRef.current = false;
    setDraft(cloneDraft(initialDraft.current));
    for (const role of draft.roles) selection.clearEffort(role.id);
    setAnnouncement("");
    setSavedNotice(false);
    setSaveFailed(false);
    setSelectionBlocked("");
    setNewRoleType("build");
    if (!embedded) navigate({ name: "crew", tab: "team" });
  };

  const handleSave = async () => {
    if (locked) return;
    userEditedRef.current = true;
    rescanAbortRef.current?.abort();
    setSavedNotice(false);
    setSaveFailed(false);
    setSelectionBlocked("");
    // Only enabled bots can run; disabled bots never block saving.
    const enabledRoles = draft.roles.filter((role) => role.enabled);
    const blocked =
      enabledRoles.map((role) => reviewerOnlyBlockedReason(engines, role.provider, role.role)).find(Boolean)
      ?? selectionSaveBlock(enabledRoles, selection, byEngine, liveModelsFor);
    if (blocked) {
      setSelectionBlocked(blocked);
      return;
    }
    setSaving(true);
    const hasTouchedSelections = enabledRoles.some((role) => selection.touched[role.id]);
    const previousProfile = hasTouchedSelections ? await fetchProjectProfileForRollback(effectiveProjectId) : null;
    const activeTurnLimit = draft.turnLimit ?? global.turnLimit;
    const pinnedCeiling = draft.chiefWakeCeiling ?? effectiveChiefWakeCeiling(
      { chiefWakeCeiling: null, turnLimit: activeTurnLimit },
      activeTurnLimit,
    );
    const nextProfile: ProjectCrewProfile = {
      ...draft,
      chiefWakeCeiling: pinnedCeiling,
      projectId: effectiveProjectId,
      status: "ready",
      useGlobalDefaults: false,
    };
    const saved = await saveTeamSetup(nextProfile);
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
        saved,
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
    if (applied.length > 0 || !embedded) {
      await hydrateProject(effectiveProjectId, undefined, "require-fresh").catch(() => undefined);
    }
    if (!mounted.current) return;
    setSaving(false);
    if (embedded) {
      const synced = cloneDraft(nextProfile);
      userEditedRef.current = false;
      initialDraft.current = synced;
      setDraft(synced);
      setSavedNotice(true);
      onSaved?.();
      return;
    }
    navigate({ name: "crew", tab: "team" });
  };

  return (
    <div className={embedded ? "ch-setup ch-setup-embedded" : "ch-root ch-setup"}>
      <CrewProjectSetupHeader
        embedded={embedded}
        projectName={projectName}
        saving={saving}
        locked={locked}
        savedNotice={savedNotice}
        onCancel={handleCancel}
        onSave={() => void handleSave()}
      />

      <div className={embedded ? "ch-body-embedded" : "ch-body"}>
        <CrewSetupProposalBanner
          probing={probing}
          status={draft.status}
          projectName={projectName}
          installedProviders={installedProviders}
          chiefAvatar={chiefAvatar}
          animated={animated}
        />

        <CrewSetupStatusAlerts
          loading={loading}
          probing={probing}
          selectionBlocked={selectionBlocked}
          saveFailed={saveFailed}
          onRetry={() => {
            setLoading("reading");
            setReadAttempt((attempt) => attempt + 1);
          }}
        />

        <fieldset className="ch-setup-fields" disabled={locked}>
          <section
            className="ch-section-card ch-setup-roles cr-setup-card"
            aria-label="Role mapping"
          >
            <div className="ch-section-head">
              <h2>Team roles</h2>
              <div className="ch-role-add">
                <NativeButton variant="secondary" size="sm" disabled={locked} onClick={() => void handleRescan()}>
                  {probing ? "Scanning…" : "Re-scan"}
                </NativeButton>
                <NativeSelect
                  ariaLabel="New role type"
                  className="ch-role-type-add"
                  options={hasChief ? CUSTOM_BOT_ROLE_OPTIONS : [{ value: "chief", label: BOT_ROLE_LABELS.chief }, ...CUSTOM_BOT_ROLE_OPTIONS]}
                  value={effectiveNewRoleType}
                  disabled={locked}
                  onChange={(value) => setNewRoleType(value as HomeBotRole)}
                />
                <NativeButton ref={addRoleBtnRef} variant="ghost" size="sm" onClick={() => handleAddRole(effectiveNewRoleType)}>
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
                addRoleBtnRef={addRoleBtnRef}
                selectionViews={selection.views}
                selectionEfforts={selection.efforts}
                onEffortChange={handleEffortChange}
              />
            </div>
          </section>

          <SetupRulesCard
            draft={draft}
            global={global}
            onWorkMode={setWorkMode}
            onStepParallelBots={stepParallelBots}
            onAddCheck={addCheck}
            onRemoveCheck={removeCheck}
            onDefaultThreadMode={setDefaultThreadMode}
            onChiefCommsMode={setChiefCommsMode}
            onChiefWakeCeiling={setChiefWakeCeiling}
            onWorktreeCleanup={setWorktreeCleanup}
          />
        </fieldset>
      </div>
    </div>
  );
}
