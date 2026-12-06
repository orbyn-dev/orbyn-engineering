import { recordUserPrompt } from "../../workspace";
import { useDraftModelDefaults } from "../useDraftModelDefaults";
import { useDraftCheckout } from "../useDraftCheckout";
import { ArrowUp, Bot, ChevronDown, Folder, GitBranch, Layers, Paperclip, ShieldOff, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api } from "../api";
import { useCommand } from "../../../product/shell/shortcuts";
import type { PermissionMode, Project } from "../../../api/types";
import { slugify } from "../../../lib/format";
import { toFailure } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { SkillsNotice } from "../SkillsNotice";
import "../onboarding.css";
import { NoProjects } from "../NoProjects";
import { IconButton } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Menu } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { grantsOf, grantText, plain, profileLine, profilesApi, usable, useProfiles, type ApplyProfileAnswer, type Profile, type ProfileGrant } from "../../profiles";
import { Loading, NarrowBack } from "../../../product/ui/states";
import { ACCESS, shownAccess } from "../../../product/composer/access";
import { UnmanagedLabel } from "../../../product/engines/UnmanagedLabel";
import { isUnmanaged } from "../../../product/engines/unmanaged";
import { ModelPickerTrigger } from "../../thread";
import { DraftProjectPicker } from "../DraftProjectPicker";
import { DRAFT_KEY, SCRATCH, useDraftStore } from "../../../product/state/draftStore";
import { DraftModelControls } from "./DraftModelControls";
import { SnapshotCapturingChip, SnapshotDraftChip, isSnapShotSource, sourceBodyToSend, useSnapshot, useSnapshotDraftFlow, withoutAccessibleText, type SnapShotSource } from "../../snapshot";
import { RepoStart } from "./RepoStart";
import { NamingBranch, useNamingWait } from "./NamingBranch";
import { branchNameSeed, recentWorktreePurposes, uniquePurpose, useThreadList, type ModelChoice, type OpenMenu } from "./draftHelpers";
import { SUGGESTIONS } from "./suggestions";

export { SCRATCH } from "../../../product/state/draftStore";

/** The default screen: a composer for a thread that doesn't exist until you send. */
export function DraftView({ projectId }: { projectId: string | null }) {
  const projects = useVisibleProjects();
  const engines = useWorkspace((state) => state.engines.data);
  const putThread = useWorkspace((state) => state.putThread);
  const threads = useThreadList();
  const targets = useWorkspace((state) => state.managed.data?.targets);
  const sendShortcut = useUi((state) => state.sendShortcut);
  const addPrompt = useThreadLogs((state) => state.addPrompt);
  const field = useRef<HTMLTextAreaElement>(null);
  const [chosenProject, setChosenProject] = useState(projectId);
  const lastModel = useUi((state) => state.lastModel);
  const setPrefs = useUi((state) => state.setPrefs);
  const [chosenAccess, setAccess] = useState<PermissionMode>("supervised");
  const [optionDraft, setOptionDraft] = useState<{ owner: string; values: Record<string, string> } | null>(null);
  const prompt = useUi((state) => state.drafts[DRAFT_KEY] ?? "");
  const setDraft = useUi((state) => state.setDraft);
  const setPalette = useUi((state) => state.setPalette);
  const files = useDraftStore((state) => state.files);
  const setFiles = useDraftStore((state) => state.setFiles);
  const snapShots = useDraftStore((state) => state.snapShots);
  const setSnapShots = useDraftStore((state) => state.setSnapShots);
  const reused = useDraftStore((state) => state.reuseWorktree);
  const setReused = useDraftStore((state) => state.setReuseWorktree);
  const currentCheckout = useDraftStore((state) => state.currentCheckout);
  const fileInput = useRef<HTMLInputElement>(null);
  const snapshot = useSnapshotDraftFlow({
    kind: "draft",
    threadId: null,
    label: "new-thread composer",
    receive: async (draft) => {
      setSnapShots([...useDraftStore.getState().snapShots, {
        key: draft.captureId,
        file: draft.file,
        name: draft.name,
        preview: draft.preview,
        source: draft.source,
        captureId: draft.captureId,
      }]);
    },
  });
  const removeSnapshotText = (key: string) => {
    setSnapShots(useDraftStore.getState().snapShots.map((entry) => entry.key === key
      ? { ...entry, source: isSnapShotSource(entry.source) ? withoutAccessibleText(entry.source) : entry.source }
      : entry));
  };
  const dropSnapshot = (key: string, captureId: string) => {
    const shot = useDraftStore.getState().snapShots.find((entry) => entry.key === key);
    if (shot) URL.revokeObjectURL(shot.preview);
    void useSnapshot.getState().discard(captureId);
    setSnapShots(useDraftStore.getState().snapShots.filter((entry) => entry.key !== key));
  };
  const adoptLayout = useUi((state) => state.adoptDraftLayout);
  const [picker, setPicker] = useState<DOMRect | null>(null);
  const [openTraits, setOpenTraits] = useState<((element: HTMLElement) => void) | null>(null);
  const scratch = chosenProject === SCRATCH;
  const project: Project | null = scratch ? null : (projects?.find((p) => p.id === chosenProject) ?? projects?.[0] ?? null);
  const modelDefaults = useDraftModelDefaults(project?.id ?? null, engines, lastModel);
  const { installed, engine, model: pickedModel, effort: pickedEffort, choose: setChoice } = modelDefaults;
  const optionOwner = JSON.stringify([project?.id ?? null, engine?.id, pickedModel]);
  const extras = optionDraft?.owner === optionOwner ? optionDraft.values : {};
  const setExtras = (values: Record<string, string>) => setOptionDraft({ owner: optionOwner, values });
  const { worktree, setWorktree, loading: checkoutLoading, error: checkoutError } = useDraftCheckout(project, reused, currentCheckout);
  useEffect(() => {
    if (currentCheckout) useDraftStore.getState().setCurrentCheckout(false);
  }, [currentCheckout]);
  const sendBackground = useRef<() => boolean>(() => false);
  useCommand("composer.sendBackground", () => sendBackground.current());
  const checkoutButton = useRef<HTMLButtonElement>(null);
  const previousWorktrees = useRef<string[]>([]);
  useCommand("composer.workspace", () => {
    if (!checkoutButton.current) return false;
    checkoutButton.current.click();
  });
  useCommand("composer.previousWorktree", () => {
    const latest = previousWorktrees.current[0];
    if (!latest) return false;
    setReused(latest);
  });
  const [baseBranch, setBaseBranch] = useState("");
  const [menu, setMenu] = useState<OpenMenu | null>(null);
  const [profileMenu, setProfileMenu] = useState<{ x: number; y: number } | null>(null);
  const [confirmDefault, setConfirmDefault] = useState<{ profile: Profile; grants: ProfileGrant[]; background: boolean } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const naming = useNamingWait(project?.id ?? null, busy && worktree !== null && worktree !== reused);
  const { list: profileList } = useProfiles();
  const scope = project?.id ?? null;
  const [draftOverride, setDraftOverride] = useState<{
    scope: string | null;
    modelEdited: boolean;
    accessEdited: boolean;
    profileId: string | null | undefined;
  }>({ scope: null, modelEdited: false, accessEdited: false, profileId: undefined });
  const scoped = draftOverride.scope === scope
    ? draftOverride
    : { scope, modelEdited: false, accessEdited: false, profileId: undefined };

  const unmanaged = isUnmanaged(engine);
  const isProfileStartable = (candidate: Profile | null): candidate is Profile => {
    if (!candidate || !usable(candidate)) return false;
    if (candidate.engine !== null) {
      const target = installed.find((entry) => entry.id === candidate.engine);
      return target !== undefined && !isUnmanaged(target);
    }
    return engine !== null && !unmanaged;
  };
  const defaultProfile = profileList?.default_profile_id
    ? (profileList.profiles.find((one) => one.id === profileList.default_profile_id) ?? null)
    : null;
  const selectedProfile = scoped.profileId === null
    ? null
    : typeof scoped.profileId === "string"
      ? (profileList?.profiles.find((one) => one.id === scoped.profileId) ?? null)
      : (isProfileStartable(defaultProfile) ? defaultProfile : null);
  const activeProfile = !unmanaged && isProfileStartable(selectedProfile) ? selectedProfile : null;
  const profileEdited = activeProfile !== null && (scoped.modelEdited || scoped.accessEdited);

  useEffect(() => {
    if (scoped.profileId !== undefined || !isProfileStartable(defaultProfile)) return;
    if (modelDefaults.loading || modelDefaults.error) return;
    const switchesEngine = !scoped.modelEdited && !modelDefaults.explicit && defaultProfile.engine !== null && engine?.id !== defaultProfile.engine;
    if (unmanaged && !switchesEngine) return;
    if (!scoped.accessEdited && chosenAccess !== defaultProfile.permission_mode) {
      setAccess(defaultProfile.permission_mode);
    }
    if (switchesEngine && defaultProfile.engine !== null) {
      setChoice({ engine: defaultProfile.engine, model: null, effort: null });
    }
  }, [
    scope,
    defaultProfile?.id,
    defaultProfile?.engine,
    defaultProfile?.permission_mode,
    modelDefaults.loading,
    modelDefaults.error,
    modelDefaults.explicit,
    engine?.id,
    unmanaged,
    installed.length,
    scoped.profileId,
    scoped.accessEdited,
    scoped.modelEdited,
  ]);

  // The frame is mounted before projects and engines arrive, so the composer takes focus once it shows. Only when nothing else
  // holds it: a person who put focus on a sidebar row meanwhile (and is about to press F2 there) keeps it.
  const pending = !projects || !engines;
  useLayoutEffect(() => {
    if (pending) return;
    const held = document.activeElement;
    if (!held || held === document.body || held.tagName === "MAIN" || held.closest(".draft-layout")) field.current?.focus();
  }, [pending]);
  useEffect(() => {
    setPrefs({ draftProject: chosenProject });
  }, [chosenProject, setPrefs]);

  // A mode the chosen engine does not offer would run Supervised, so it starts that way.
  const access = shownAccess(engine, chosenAccess);

  if (!pending && !project && !scratch) return <NoProjects />;

  const branch = targets?.find((target) => target.project_id === project?.id)?.branch ?? null;
  const setPrompt = (text: string) => setDraft(DRAFT_KEY, text);
  const AccessIcon = ACCESS[access].icon;

  const earlier = recentWorktreePurposes(threads, project?.id ?? null);
  previousWorktrees.current = earlier;

  const open = (kind: OpenMenu["kind"], element: HTMLElement) => {
    const rect = element.getBoundingClientRect();
    setMenu({ kind, x: rect.left, y: rect.bottom + 4 });
  };

  const untrusted = () => {
    if (!project || project.trusted) return false;
    navigate({ name: "trust", projectId: project.id, threadId: null });
    return true;
  };

  /** Creates and starts one thread, leaving the draft and the route alone. */
  const launch = async (choice: ModelChoice, purpose: string | null, text: string, applyProfile: Profile | null, ackGrants: ProfileGrant[]) => {
    const newWorktree = purpose !== null && purpose !== reused;
    const thread = await api.createThread({
      ...(project ? { project_id: project.id } : {}),
      engine: choice.engine,
      model: choice.model,
      title: null,
      worktree: purpose,
      ...(newWorktree ? { branch_name_seed: branchNameSeed(text) } : {}),
      ...(newWorktree && baseBranch.trim() ? { base_branch: baseBranch.trim() } : {}),
      skill_profile: null,
    });
    putThread(thread);
    let appliedAnswer: ApplyProfileAnswer | null = null;
    if (applyProfile) {
      appliedAnswer = await profilesApi().applyToThread(thread.id, {
        profile_id: applyProfile.id,
        seen_revision: applyProfile.revision,
        ...(ackGrants.length > 0 ? { ack_grants: ackGrants } : {}),
      });
      putThread({
        ...thread,
        engine: appliedAnswer.applied.engine ?? thread.engine,
        model: appliedAnswer.applied.model ?? thread.model,
        ...(appliedAnswer.application ? { profile_application: appliedAnswer.application } : {}),
        ...(appliedAnswer.applied.permission_mode && thread.lifecycle
          ? { lifecycle: { ...thread.lifecycle, permission_mode: appliedAnswer.applied.permission_mode } }
          : {}),
      });
    }
    const attached = await Promise.all(files.map((file) => api.uploadAttachment(thread.id, file)));
    const shots = await Promise.all(snapShots.map(async (shot) => {
      try {
        const kept = await api.uploadAttachment(thread.id, shot.file);
        if (isSnapShotSource(shot.source)) await api.attachmentSource(kept.id, sourceBodyToSend(shot.source, useUi.getState().snapshotIncludeAccessibility));
        return kept;
      } catch (failure) {
        await useSnapshot.getState().discard(shot.captureId);
        throw failure;
      }
    }));
    const run = await api.startRun(
      thread.id,
      text,
      [...attached, ...shots].map((file) => file.id),
      {
        ...(pickedEffort ? { effort: pickedEffort } : {}),
        ...(Object.keys(extras).length > 0 ? { options: extras } : {}),
        ...(unmanaged || appliedAnswer || access === "supervised" ? {} : { permission_mode: access }),
      },
    );
    addPrompt(thread.id, { runId: run.id, text });
    return thread;
  };

  /** A model picked in the composer or in the repository dialog: the same choice, so both show it. */
  const pickModel = (next: ModelChoice) => {
    const picked = { ...next, effort: engine && next.engine === engine.id && next.model === pickedModel ? pickedEffort : null };
    setExtras({});
    setDraftOverride({ ...scoped, modelEdited: true });
    setChoice(picked);
    setPrefs({ lastModel: picked });
  };

  const pickAccess = (mode: PermissionMode) => {
    setDraftOverride({ ...scoped, accessEdited: true });
    setAccess(mode);
  };

  const applyDraftProfile = (profile: Profile) => {
    setDraftOverride({ scope, modelEdited: false, accessEdited: false, profileId: profile.id });
    setAccess(profile.permission_mode);
    if (profile.engine !== null) {
      setChoice({ engine: profile.engine, model: null, effort: null });
    }
  };

  const send = async (ackGrants: ProfileGrant[] = []) => {
    const text = prompt.trim();
    if (!text || busy || checkoutLoading || checkoutError || modelDefaults.loading || modelDefaults.error || !engine || untrusted()) return;
    const targetProfile = !unmanaged && activeProfile && !profileEdited ? activeProfile : null;
    if (targetProfile && ackGrants.length === 0) {
      const grants = grantsOf(targetProfile);
      if (grants.length > 0) {
        setConfirmDefault({ profile: targetProfile, grants, background: false });
        return;
      }
    }
    setBusy(true);
    setError(null);
    try {
      const purpose = worktree === null ? null : worktree === reused ? worktree : slugify(worktree) || uniquePurpose(text);
      const thread = await launch({ engine: engine.id, model: pickedModel }, purpose, text, targetProfile, ackGrants);
      recordUserPrompt();
      setPrefs({ lastModel: { engine: engine.id, model: pickedModel, effort: pickedEffort } });
      adoptLayout(thread.id);
      setPrompt("");
      setFiles([]);
      setSnapShots([]);
      setReused(null);
      navigate({ name: "thread", id: thread.id });
    } catch (failure) {
      setError(toFailure(failure).message);
      setBusy(false);
    }
  };

  /** Starts without leaving: the next draft keeps its checkout choice, each send its own worktree. */
  const startInBackground = async (ackGrants: ProfileGrant[] = []) => {
    const text = prompt.trim();
    if (!text || busy || checkoutLoading || checkoutError || modelDefaults.loading || modelDefaults.error || !engine || untrusted()) return;
    const targetProfile = !unmanaged && activeProfile && !profileEdited ? activeProfile : null;
    if (targetProfile && ackGrants.length === 0) {
      const grants = grantsOf(targetProfile);
      if (grants.length > 0) {
        setConfirmDefault({ profile: targetProfile, grants, background: true });
        return;
      }
    }
    setBusy(true);
    setError(null);
    try {
      const purpose =
        worktree === null ? null : worktree === reused ? worktree : uniquePurpose(worktree);
      const thread = await launch({ engine: engine.id, model: pickedModel }, purpose, text, targetProfile, ackGrants);
      setPrompt("");
      setFiles([]);
      setSnapShots([]);
      useUi.getState().pushToast(`Started ${thread.title}`);
      recordUserPrompt();
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusy(false);
      field.current?.focus();
    }
  };

  sendBackground.current = () => {
    if (!prompt.trim() || busy || checkoutLoading || checkoutError || modelDefaults.loading || modelDefaults.error || !engine) return false;
    void startInBackground();
    return true;
  };

  return (
    <div className="draft-layout" data-pending={pending ? "" : undefined} aria-busy={pending || undefined}>
      {pending ? (
        <div className="draft-pending">
          <Loading label="Loading" rows={3} />
        </div>
      ) : null}
      <section className="draft-main thread-main" aria-label="New thread">
        <header className="topbar">
          <NarrowBack />
          <div className="crumbs">
            <span className="crumb-title">
              New thread
            </span>
            <span className="page-sub">
              <span className="page-sub-item">{project?.name ?? "No project"}</span>
            </span>
          </div>
        </header>
    <div className="thread-stage draft-stage" data-hero>
      <div className="composer-lane">
        <div className="composer-group">
          <div className="composer-stack">
            <div className="hero">
              <h1 className="hero-title" tabIndex={-1} data-page-title>
                {project ? (
                  <>
                    What should we build in{" "}
                    <button
                      type="button"
                      className="hero-project"
                      aria-haspopup="listbox"
                      aria-expanded={picker !== null}
                      onClick={(event) => setPicker(event.currentTarget.getBoundingClientRect())}
                    >
                      {project.name}
                      <ChevronDown size={14} aria-hidden />
                    </button>
                    ?
                  </>
                ) : (
                  "What should we work on?"
                )}
              </h1>
              <p className="hero-sub">
                {project ? (
                  <button type="button" className="hero-link" onClick={() => setChosenProject(SCRATCH)}>
                    or start without a project
                  </button>
                ) : (
                  <button
                    type="button"
                    className="hero-project"
                    aria-haspopup="listbox"
                    aria-expanded={picker !== null}
                    onClick={(event) => setPicker(event.currentTarget.getBoundingClientRect())}
                  >
                    No project
                    <ChevronDown size={14} aria-hidden />
                  </button>
                )}
              </p>
              <SkillsNotice />
              {(project || pending) && !prompt && !naming ? (
                <div className="draft-suggestions" role="group" aria-label="Suggestions">
                  {SUGGESTIONS.map(({ icon: Icon, label, text }) => (
                    <button
                      key={label}
                      type="button"
                      onClick={() => {
                        setPrompt(text);
                        field.current?.focus();
                      }}
                    >
                      <Icon size={14} aria-hidden />
                      {label}
                    </button>
                  ))}
                </div>
              ) : null}
            </div>
            <form
              className="composer"
              aria-busy={naming || undefined}
              onSubmit={(event) => {
                event.preventDefault();
                void send();
              }}
            >
              <div className="composer-inner">
                {error || checkoutError || modelDefaults.error ? (
                  <p className="field-error composer-error" role="alert">
                    {error ?? checkoutError ?? modelDefaults.error}
                    {modelDefaults.error ? <button type="button" onClick={modelDefaults.reload}>Retry</button> : null}
                  </p>
                ) : null}
                <div className="composer-box">
                  {snapshot.capturing ? <SnapshotCapturingChip onCancel={snapshot.cancel} /> : null}
                  {snapShots.map((shot) => (
                    <SnapshotDraftChip
                      key={shot.key}
                      name={shot.name}
                      preview={shot.preview}
                      source={shot.source as SnapShotSource}
                      onRemove={() => dropSnapshot(shot.key, shot.captureId)}
                      onRemoveText={() => removeSnapshotText(shot.key)}
                    />
                  ))}
                  {files.length > 0 ? (
                    <ul className="attachment-strip" aria-label="Attachments">
                      {files.map((file, at) => (
                        <li key={`${file.name}:${at}`}>
                          <span>{file.name}</span>
                          <button
                            type="button"
                            aria-label={`Remove ${file.name}`}
                            onClick={() => setFiles(files.filter((_, index) => index !== at))}
                          >
                            <X size={12} aria-hidden />
                          </button>
                        </li>
                      ))}
                    </ul>
                  ) : null}
                  <textarea
                    ref={field}
                    rows={1}
                    value={prompt}
                    data-autofocus
                    aria-label="Message"
                    placeholder="Ask anything. @ files, $ skills, / commands"
                    onChange={(event) => setPrompt(event.target.value)}
                    onKeyDown={(event) => {
                      if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return;
                      const enterSends = sendShortcut === "enter" || (sendShortcut === "mod-enter-multiline" && !prompt.includes("\n"));
                      const mod = event.metaKey || event.ctrlKey;
                      // Where Enter sends, a modifier is the shell's rule to start in the background.
                      if (enterSends ? mod : !mod) return;
                      event.preventDefault();
                      event.stopPropagation();
                      void send();
                    }}
                  />
                  <div className="composer-bar">
                    <span className="composer-left">
                      <input
                        ref={fileInput}
                        type="file"
                        multiple
                        hidden
                        aria-label="Attach files"
                        onChange={(event) => {
                          setFiles([...files, ...(event.target.files ?? [])]);
                          event.target.value = "";
                        }}
                      />
                      <IconButton label="Attach files" onClick={() => fileInput.current?.click()}>
                        <Paperclip size={16} aria-hidden />
                      </IconButton>
                      {snapshot.button}
                    </span>
                    {profileList && !unmanaged && activeProfile ? (
                      <button
                        type="button"
                        className="composer-control prf-chip"
                        aria-haspopup="menu"
                        aria-label={`Profile: ${plain(activeProfile.name, 24)}${profileEdited ? ", edited" : ""}`}
                        onClick={(event) => {
                          const box = event.currentTarget.getBoundingClientRect();
                          setProfileMenu({ x: box.left, y: box.top - 4 });
                        }}
                      >
                        <Layers size={14} aria-hidden />
                        <span>{plain(activeProfile.name, 24)}{profileEdited ? ", edited" : ""}</span>
                      </button>
                    ) : null}
                    {engine ? (
                      <DraftModelControls
                        engines={installed}
                        engine={engine.id}
                        model={pickedModel}
                        effort={pickedEffort}
                        extras={extras}
                        access={unmanaged ? null : access}
                        register={setOpenTraits}
                        onModel={pickModel}
                        onEffort={(value) => {
                          const picked = { engine: engine.id, model: pickedModel, effort: value };
                          setDraftOverride({ ...scoped, modelEdited: true });
                          setChoice(picked);
                          setPrefs({ lastModel: picked });
                        }}
                        onOption={(option, value) => setExtras({ ...extras, [option]: value })}
                        onAccess={pickAccess}
                      />
                    ) : installed.length > 0 ? (
                      <ModelPickerTrigger engines={installed} selected={{ engine: installed[0]!.id, model: null }}
                        onPick={(next) => {
                          const picked = { ...next, effort: null };
                          setDraftOverride({ ...scoped, modelEdited: true });
                          setChoice(picked); setPrefs({ lastModel: picked });
                        }} />
                    ) : (
                      <span className="composer-control">
                        <Bot size={14} aria-hidden />
                        No engine
                      </span>
                    )}
                    <button type="submit" className="send-btn" aria-label="Send" disabled={!prompt.trim() || busy || checkoutLoading || !!checkoutError || modelDefaults.loading || !!modelDefaults.error || !engine}>
                      <ArrowUp size={16} aria-hidden />
                    </button>
                  </div>
                </div>
                {naming ? <NamingBranch /> : null}
                <div className="composer-context">
                  {project ? (
                  <dl>
                    <div>
                      <dt className="sr-only">Checkout</dt>
                      <dd>
                        {project.is_git ? (
                          <button
                            ref={checkoutButton}
                            type="button"
                            className="context-action"
                            aria-haspopup="menu"
                            onClick={(event) => open("checkout", event.currentTarget)}
                          >
                            <Folder size={12} aria-hidden />
                            {worktree === null ? "Current checkout" : worktree === reused ? "This worktree" : "New worktree"}
                          </button>
                        ) : (
                          // Worktrees need Git, so a plain folder offers no choice.
                          <span title="Worktrees need a Git repository">
                            <Folder size={12} aria-hidden />
                            This folder
                          </span>
                        )}
                      </dd>
                    </div>
                    {worktree === null && branch ? (
                      <div>
                        <dt className="sr-only">Branch</dt>
                        <dd>
                          <GitBranch size={12} aria-hidden />
                          {branch}
                        </dd>
                      </div>
                    ) : null}
                    {worktree !== null ? (
                      <div>
                        <dt className="sr-only">Worktree purpose</dt>
                        <dd>
                          <GitBranch size={12} aria-hidden />
                          {worktree === reused ? (
                            worktree
                          ) : (
                            <input
                              className="worktree-purpose"
                              aria-label="Worktree purpose"
                              placeholder="purpose"
                              value={worktree}
                              spellCheck={false}
                              onChange={(event) => setWorktree(event.target.value)}
                            />
                          )}
                        </dd>
                      </div>
                    ) : null}
                    {worktree !== null && worktree !== reused ? (
                      <div>
                        <dt className="sr-only">Base branch</dt>
                        <dd>
                          <input
                            className="worktree-purpose"
                            aria-label="Base branch"
                            placeholder="from default"
                            value={baseBranch}
                            spellCheck={false}
                            onChange={(event) => setBaseBranch(event.target.value)}
                          />
                        </dd>
                      </div>
                    ) : null}
                    {engine ? <RepoStart project={project} engines={installed} engine={engine} model={pickedModel} access={access} onModel={pickModel} onAccess={pickAccess} /> : null}
                  </dl>
                  ) : (
                    <span />
                  )}
                  {unmanaged ? (
                    <UnmanagedLabel engine={engine} variant="text" icon={<ShieldOff size={12} aria-hidden />} note />
                  ) : (
                    <button
                      type="button"
                      className="context-action"
                      aria-haspopup="menu"
                      aria-label={`Permissions: ${ACCESS[access].label}`}
                      onClick={(event) => openTraits?.(event.currentTarget)}
                    >
                      <AccessIcon size={12} aria-hidden />
                      {ACCESS[access].label}
                    </button>
                  )}
                </div>
              </div>
            </form>
          </div>
        </div>
      </div>
      <Presence>{menu ? (
        <Menu
          x={menu.x}
          y={menu.y}
          label={menu.kind}
          onClose={() => setMenu(null)}
          items={[
            {
              label: "Current checkout",
              selected: worktree === null,
              onSelect: () => {
                setWorktree(null);
                setReused(null);
              },
            },
            ...(reused ? [{ label: "This worktree", selected: worktree === reused, onSelect: () => setWorktree(reused) }] : []),
            {
              label: "New worktree",
              selected: worktree !== null && worktree !== reused,
              onSelect: () => setWorktree(""),
            },
            ...earlier.map((purpose, at) => ({
              label: purpose,
              separatorBefore: at === 0,
              selected: worktree === purpose && purpose === reused,
              onSelect: () => setReused(purpose),
            })),
          ]}
        />
      ) : null}</Presence>
      <Presence>{profileMenu && profileList ? (
        <Menu
          x={profileMenu.x}
          y={profileMenu.y}
          origin="bottom left"
          label="Draft profiles"
          onClose={() => setProfileMenu(null)}
          items={[
            ...[...profileList.profiles].sort((a, b) => Number(b.builtin) - Number(a.builtin)).map((profile) => {
              const ok = isProfileStartable(profile);
              return {
                label: plain(profile.name, 40),
                selected: activeProfile?.id === profile.id,
                disabled: !ok,
                content: (
                  <span className="prf-pick">
                    <b>{plain(profile.name, 40)}</b>
                    <small>{profileLine(profile, profile.engine ?? "Keep the thread’s engine")}</small>
                  </span>
                ),
                onSelect: () => applyDraftProfile(profile),
              };
            }),
            {
              label: "Clear profile",
              separatorBefore: true,
              onSelect: () => setDraftOverride({ ...scoped, profileId: null }),
            },
          ]}
        />
      ) : null}</Presence>
      {confirmDefault ? (
        <ConfirmDialog
          title={`Apply ${plain(confirmDefault.profile.name, 40)}?`}
          confirmLabel="Apply"
          tone="danger"
          cancelFocus
          onClose={() => setConfirmDefault(null)}
          onConfirm={async () => {
            const held = confirmDefault;
            setConfirmDefault(null);
            if (held.background) await startInBackground(held.grants);
            else await send(held.grants);
          }}
        >
          <p>This profile grants:</p>
          <ul className="prf-grants">{confirmDefault.grants.map((code) => <li key={code}>{grantText(code)}</li>)}</ul>
          <p className="field-hint">You are asked again the next time you apply it.</p>
        </ConfirmDialog>
      ) : null}
      {picker ? (
        <DraftProjectPicker
          projects={projects ?? []}
          current={project?.id ?? ""}
          anchor={picker}
          onClose={() => setPicker(null)}
          onPick={(next) => {
            if (next.id !== project?.id) setReused(null);
            setChosenProject(next.id);
            setPicker(null);
            field.current?.focus();
          }}
          onAdd={() => {
            setPicker(null);
            setPalette("add-project");
          }}
        />
      ) : null}
    </div>
      </section>
    </div>
  );
}
