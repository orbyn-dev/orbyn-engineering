import { recordUserPrompt } from "../../workspace";
import { useSmartDictation, ComposerDictationBar, ComposerVoiceTray, LiveVoiceCallOverlay, LiveVoiceHeader } from "../../voice";
import { useDraftModelDefaults } from "../useDraftModelDefaults";
import { useDraftPreviewScope } from "../../../product/state/navigation/filePreview";
import { useDraftCheckout } from "../useDraftCheckout";
import { Bot, Paperclip, ShieldOff, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api } from "../api";
import { useCommand } from "../../../product/shell/shortcuts";
import type { Project } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import "../onboarding.css";
import "../styles/draftView.css";
import { NoProjects } from "../NoProjects";
import { IconButton } from "../../../ui/controls";
import { Menu } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { ErrorState, Loading } from "../../../product/ui/states";
import { ACCESS, shownAccess } from "../../../product/composer/access";
import { pasteFiles, UNREADABLE_IMAGE } from "../../../product/composer/clipboard/pasteFiles";
import { canDrawImageThumbnail } from "../../../product/projects/projectImagePreview";
import { UnmanagedLabel } from "../../../product/engines/UnmanagedLabel";
import { isUnmanaged } from "../../../product/engines/unmanaged";
import { ModelPickerTrigger, PasteKeyReview, sizeComposerField, usePasteKeyGuard } from "../../thread";
import { DraftProjectPicker } from "../DraftProjectPicker";
import { DRAFT_KEY, hasNewDraft, SCRATCH, useDraftStore } from "../../../product/state/draftStore";
import { MissingDraftProject, ReviewLaunch } from "./DraftRecovery";
import { DraftCheckoutFields } from "./DraftCheckoutFields";
import { DraftComposerActions } from "./composer/DraftComposerActions";
import { startDraftVoice } from "./composer/startDraftVoice";
import { DraftFallbackBanner } from "./DraftFallbackBanner";
import { DraftThumbnail } from "./attachments/DraftThumbnail";
import { DraftHero } from "./DraftHero";
import { DraftModelControls } from "./DraftModelControls";
import { SnapshotCapturingChip, SnapshotDraftChip, useSnapshot, useSnapshotDraftFlow, snapshotSubmission, withSnapshotUploads, type SnapShotSource, type SnapShotDraft } from "../../snapshot";
import { RepoStart } from "./RepoStart";
import { NamingBranch, useNamingWait } from "./NamingBranch";
import { useDraftCrewControls } from "./DraftCrewControls";
import { buildDraftCreateThreadPayload, checkoutMenuItems, insertTranscriptAt, keyedFiles, recentWorktreePurposes, removeSnapshotText, resolveDraftWorktreePurpose, spliceTextAt, useDefaultAccessMode, useDraftSnapshotFocus, useReturnFocusOnClear, useThreadList, type ModelChoice, type OpenMenu } from "./draftHelpers";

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
  const [chosenProject, setChosenProject] = useState(() => {
    const ui = useUi.getState();
    return hasNewDraft(ui.drafts[DRAFT_KEY]) ? ui.draftProject ?? projectId : projectId;
  });
  const projectsError = useWorkspace((state) => state.projects.error);
  const enginesError = useWorkspace((state) => state.engines.error);
  const launchState = useDraftStore((state) => state.launch);
  const missingAttachments = useDraftStore((state) => state.missingAttachments);
  const lastModel = useUi((state) => state.lastModel);
  const preferencesRevision = useUi((state) => state.preferencesRevision);
  const setPrefs = useUi((state) => state.setPrefs);
  const { chosenAccess, accessReady, pickAccess } = useDefaultAccessMode(preferencesRevision);
  const pendingCaret = useRef<number | null>(null);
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
  const snapshotRemoveFocus = useDraftSnapshotFocus(snapShots, field);
  const dropSnapshot = (key: string, captureId: string, index: number) => {
    snapshotRemoveFocus.arm(key, index);
    const shot = useDraftStore.getState().snapShots.find((entry) => entry.key === key);
    if (shot) URL.revokeObjectURL(shot.preview);
    void useSnapshot.getState().discard(captureId);
    setSnapShots(useDraftStore.getState().snapShots.filter((entry) => entry.key !== key));
  };
  const adoptLayout = useUi((state) => state.adoptDraftLayout);
  const [picker, setPicker] = useState<DOMRect | null>(null);
  const [openTraits, setOpenTraits] = useState<((element: HTMLElement) => void) | null>(null);
  const scratch = chosenProject === SCRATCH;
  const project: Project | null = scratch ? null : (chosenProject === null ? projects?.[0] : projects?.find((p) => p.id === chosenProject)) ?? null;
  const [busy, setBusy] = useState(false);
  const draftCrew = useDraftCrewControls(project?.id ?? null, busy);
  const modelDefaults = useDraftModelDefaults(project?.id ?? null, engines, lastModel, draftCrew.chief);
  const { installed, engine, model: pickedModel, effort: pickedEffort, choose: setChoice } = modelDefaults;
  const [dismissedFallback, setDismissedFallback] = useState<string | null>(null);
  const fallback = modelDefaults.fallback ?? null;
  const fallbackKey = fallback
    ? `${project?.id ?? ""}:${fallback.defaultSelection.engine}:${fallback.defaultSelection.model ?? ""}`
    : null;
  const activeFallback = fallback && fallbackKey !== dismissedFallback ? fallback : null;
  const focusAfterFallback = useReturnFocusOnClear(Boolean(activeFallback), field);
  const chiefMatchesDraft = Boolean(engine && engine.id === draftCrew.chief?.engine && pickedModel === (draftCrew.chief.model ?? null));
  const optionOwner = JSON.stringify([project?.id ?? null, engine?.id, pickedModel, draftCrew.chief?.options ?? null]);
  const extras = optionDraft?.owner === optionOwner ? optionDraft.values : (chiefMatchesDraft ? (draftCrew.chief?.options ?? {}) : {});
  const setExtras = (values: Record<string, string>) => setOptionDraft({ owner: optionOwner, values });
  const { worktree, setWorktree, loading: checkoutLoading, error: checkoutError, reload: reloadCheckout } = useDraftCheckout(project, reused, currentCheckout);
  useDraftPreviewScope(checkoutLoading || checkoutError ? null : project?.id ?? null, worktree, reused);
  const appendSnapshots = (drafts: SnapShotDraft[]) => {
    setSnapShots([...useDraftStore.getState().snapShots, ...drafts.map((draft) => ({ ...draft, key: draft.captureId }))]);
  };
  const snapshot = useSnapshotDraftFlow({
    kind: "draft",
    scopeKey: JSON.stringify([chosenProject ?? project?.id, worktree]),
    threadId: null,
    label: "new-thread composer",
    focus: () => field.current?.focus(),
    receive: async (draft) => appendSnapshots([draft]),
    batch: { field, draftKey: DRAFT_KEY, append: appendSnapshots },
  });
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useEffect(() => { if (currentCheckout) useDraftStore.getState().setCurrentCheckout(false); }, [currentCheckout]);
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
  const [error, setError] = useState<string | null>(null);
  const pasteGuard = usePasteKeyGuard({
    scopeKey: DRAFT_KEY,
    fieldRef: field,
    onCommit: ({ text, selectionStart, selectionEnd }) => {
      if (!text) return;
      const current = useUi.getState().drafts[DRAFT_KEY] ?? "";
      setDraft(DRAFT_KEY, spliceTextAt(current, text, selectionStart, selectionEnd));
    },
  });
  const naming = useNamingWait(project?.id ?? null, busy && worktree !== null && worktree !== reused);
  const unmanaged = isUnmanaged(engine);
  const accessPending = !unmanaged && !accessReady;

  // The frame is mounted before projects and engines arrive, so the composer takes focus once it shows. Only when nothing else
  // holds it: a person who put focus on a sidebar row meanwhile (and is about to press F2 there) keeps it.
  const pending = !projects || !engines;
  useLayoutEffect(() => {
    if (pending) return;
    const held = document.activeElement;
    if (!held || held === document.body || held.tagName === "MAIN" || held.closest(".draft-layout")) field.current?.focus();
  }, [pending]);
  useLayoutEffect(() => {
    if (!field.current) { pendingCaret.current = null; return; }
    sizeComposerField(field.current, Boolean(prompt));
    if (pendingCaret.current !== null) {
      const caret = pendingCaret.current;
      pendingCaret.current = null;
      field.current.setSelectionRange(caret, caret);
    }
  }, [prompt]);
  const projectsLoaded = projects !== null;
  const target = chosenProject ?? project?.id ?? null;
  const occupied = Boolean(prompt.trim() || files.length || snapShots.length || launchState || missingAttachments);
  useLayoutEffect(() => {
    if (occupied && !chosenProject && target) setChosenProject(target);
    if (chosenProject || projectsLoaded) setPrefs({ draftProject: target });
  }, [chosenProject, target, occupied, projectsLoaded, setPrefs]);

  const plainDictation = useCallback((text: string) => {
    const cur = useUi.getState().drafts[DRAFT_KEY] ?? "";
    const el = field.current;
    const inserted = insertTranscriptAt(cur, text, el?.selectionStart ?? cur.length, el?.selectionEnd ?? cur.length);
    if (!inserted) return;
    if (inserted.next === cur) { el?.focus(); el?.setSelectionRange(inserted.caret, inserted.caret); return; }
    pendingCaret.current = inserted.caret;
    setDraft(DRAFT_KEY, inserted.next);
    el?.focus();
  }, [setDraft]);
  const { insertDictatedTranscript, speechReview } = useSmartDictation({
    id: DRAFT_KEY, project: target, engine: engine?.id, model: pickedModel, field, caret: pendingCaret,
    plain: plainDictation,
  });

  // A mode the chosen engine does not offer would run Supervised, so it starts that way.
  const access = shownAccess(engine, chosenAccess);

  sendBackground.current = () => false;
  if (!projects && projectsError) return <ErrorState title="Couldn’t load projects" failure={projectsError}
    onRetry={() => void useWorkspace.getState().refreshProjects()} />;
  if (!engines && enginesError) return <ErrorState title="Couldn’t load agents" failure={enginesError}
    onRetry={() => void useWorkspace.getState().refreshEngines()} />;
  if (projects && !project && !scratch && chosenProject) return <MissingDraftProject projects={projects} choose={(id) => {
    setReused(null);
    setBaseBranch("");
    setChosenProject(id);
  }} />;
  if (!pending && !project && !scratch) return <NoProjects />;

  const branch = targets?.find((target) => target.project_id === project?.id)?.branch ?? null;
  const setPrompt = (text: string) => setDraft(DRAFT_KEY, text);
  const appendFiles = (added: File[]) => {
    setFiles([...useDraftStore.getState().files, ...added]);
    if (error === UNREADABLE_IMAGE) setError(null);
  };
  const AccessIcon = ACCESS[access].icon;

  const earlier = recentWorktreePurposes(threads, project?.id ?? null);
  previousWorktrees.current = earlier;

  const open = (kind: OpenMenu["kind"], element: HTMLElement) => {
    const rect = element.getBoundingClientRect();
    setMenu({ kind, x: rect.left, y: rect.bottom + 4, trigger: element });
  };

  const untrusted = () => {
    if (!project || project.trusted) return false;
    navigate({ name: "trust", projectId: project.id, threadId: null });
    return true;
  };

  /** Creates and starts one thread, cleaning up if Crew routing blocks before any uploads or runs. */
  const launch = async (choice: ModelChoice, purpose: string | null, text: string, includeText: boolean) => {
    const hasAttachments = files.length > 0 || snapShots.length > 0;
    const stillCurrent = () => useUi.getState().draftProject === target
      && files.every((file) => useDraftStore.getState().files.includes(file))
      && snapShots.every((shot) => useDraftStore.getState().snapShots.includes(shot));
    const selection = {
      projectId: project?.id ?? null, engine: choice.engine, model: choice.model, effort: pickedEffort,
      options: extras, modelDefaultsOverridden: modelDefaults.overridden, chief: draftCrew.chief, reused, baseBranch,
    };
    const submission = snapShots.length ? snapshotSubmission(
      snapShots, text, project ? draftCrew.mode : undefined,
      [target, selection, access, worktree],
      files, stillCurrent, includeText,
    ) : null;
    if (submission?.replay) {
      const { thread, send } = submission.replay;
      useDraftStore.setState({ launch: { phase: "sending", threadId: thread.id } });
      const run = await send();
      if (run) addPrompt(thread.id, { runId: run.id, text });
      return thread;
    }
    useDraftStore.setState({ launch: { phase: "sending", threadId: null } });
    const thread = await api.createThread(buildDraftCreateThreadPayload({
      ...selection, title: null, purpose, branchSeed: text,
    }));
    useDraftStore.setState({ launch: { phase: "sending", threadId: thread.id } });
    const routeOutcome = await draftCrew.routeChannelPost(thread.id, text, hasAttachments, setError);
    if (routeOutcome === "blocked") {
      await api.deleteThread(thread.id).catch(() => undefined);
      useDraftStore.setState({ launch: null });
      return null;
    }
    putThread(thread);
    draftCrew.rememberForThread(thread.id);
    const effort = modelDefaults.overridden ? pickedEffort : (draftCrew.chief ? thread.effort : pickedEffort);
    const options = modelDefaults.overridden || Object.keys(extras).length > 0 ? extras : (draftCrew.chief ? thread.options : extras);
    const attached = await Promise.all(files.map((file) => api.uploadAttachment(thread.id, file)));
    const run = await withSnapshotUploads(
      thread.id,
      snapShots,
      (shotIds) => {
        const ids = [...attached.map((file) => file.id), ...shotIds];
        const turn = {
          ...(effort ? { effort } : {}),
          ...(options && Object.keys(options).length > 0 ? { options } : {}),
          ...(unmanaged || access === (thread.lifecycle?.permission_mode ?? "full_access") ? {} : { permission_mode: access }),
        };
        return submission ? submission.submit({ thread, route: "run", ids, turn }) : api.startRun(thread.id, text, ids, turn);
      },
      stillCurrent,
      includeText,
    );
    if (run) addPrompt(thread.id, { runId: run.id, text });
    return thread;
  };

  /** A model picked in the composer or in the repository dialog: the same choice, so both show it. */
  const pickModel = (next: ModelChoice) => {
    const same = Boolean(engine && next.engine === engine.id && next.model === pickedModel);
    const picked = { ...next, effort: same ? pickedEffort : null };
    if (!same) setOptionDraft(null);
    setChoice(picked);
    setPrefs({ lastModel: picked });
  };

  /** Starts a thread in the foreground or background; background sends keep the draft open and use unique worktrees. */
  const submitDraft = async (background: boolean) => {
    const text = prompt.trim();
    if (pasteGuard.hasPending || pending || accessPending || missingAttachments || useDraftStore.getState().launch || !text || busy || checkoutLoading || checkoutError || modelDefaults.loading || modelDefaults.error || !engine || untrusted()) return;
    const hasAttachments = files.length > 0 || snapShots.length > 0;
    const preBlock = draftCrew.setupBlocked ? draftCrew.blockedMessage : null;
    if (preBlock) {
      setError(preBlock);
      return;
    }
    const includeText = useUi.getState().snapshotIncludeAccessibility;
    setBusy(true);
    setError(null);
    try {
      const freshBlock = await draftCrew.preflightCheck(text, hasAttachments, engine?.id);
      if (freshBlock) {
        setError(freshBlock);
        setBusy(false);
        return;
      }
      if (useDraftStore.getState().launch) {
        setBusy(false);
        return;
      }
      const purpose = resolveDraftWorktreePurpose(worktree, reused, text, background);
      const launched = await launch({ engine: engine.id, model: pickedModel }, purpose, text, includeText);
      if (!launched) {
        setBusy(false);
        return;
      }
      const thread = launched;
      useDraftStore.setState({ launch: null });
      const currentDraft = useUi.getState().drafts[DRAFT_KEY] ?? "";
      if (currentDraft === prompt) setPrompt("");
      {
        const remaining = useDraftStore.getState();
        setFiles(remaining.files.filter((file) => !files.includes(file)));
        const kept = remaining.snapShots.filter((shot) => !snapShots.some((sent) => sent.captureId === shot.captureId && sent.file === shot.file));
        for (const shot of snapShots) {
          if (!kept.some((entry) => entry.preview === shot.preview)) URL.revokeObjectURL(shot.preview);
        }
        setSnapShots(kept);
      }
      recordUserPrompt();
      if (background) {
        useUi.getState().pushToast(`Started ${thread.title}`);
      } else {
        if (!draftCrew.chief || modelDefaults.overridden) setPrefs({ lastModel: { engine: engine.id, model: pickedModel, effort: pickedEffort } });
        adoptLayout(thread.id);
        setReused(null);
        navigate({ name: "thread", id: thread.id });
      }
    } catch (failure) {
      const problem = toFailure(failure);
      const sent = useDraftStore.getState().launch;
      const uncertain = sent && (sent.threadId || problem.status === 0 || problem.status === 502 || problem.status === 504);
      useDraftStore.setState({ launch: uncertain ? { phase: "uncertain", threadId: sent.threadId } : null });
      setError(uncertain ? null : problem.message);
      if (!background) setBusy(false);
    } finally {
      if (background) {
        setBusy(false);
        field.current?.focus();
      }
    }
  };

  sendBackground.current = () => {
    if (pasteGuard.hasPending || pending || accessPending || missingAttachments || launchState || !prompt.trim() || busy || checkoutLoading || checkoutError || modelDefaults.loading || modelDefaults.error || !engine) return false;
    void submitDraft(true);
    return true;
  };

  return (
    <div className="draft-layout" data-pending={pending ? "" : undefined} aria-busy={pending || undefined}>
      {pending ? (
        <div className="draft-pending">
          <Loading label="Loading" rows={3} />
        </div>
      ) : null}
      <section className="draft-main thread-main" aria-label="New chat">
    <div className="thread-stage draft-stage" data-hero>
      <div className="composer-lane">
        <div className="composer-group">
          <div className="composer-stack">
            <DraftHero
              project={project}
              pending={pending}
              pickerOpen={picker !== null}
              projectLocked={busy || !!launchState}
              prompt={prompt}
              naming={naming}
              onOpenPicker={setPicker}
              onScratch={() => { setReused(null); setBaseBranch(""); setChosenProject(SCRATCH); }}
              onSuggestion={(text) => {
                setPrompt(text);
                field.current?.focus();
              }}
              onDismissTipFocus={() => field.current?.focus({ preventScroll: true })}
            />
            <form
              className="composer"
              aria-busy={naming || undefined}
              onSubmit={(event) => {
                event.preventDefault();
                void submitDraft(false);
              }}
            >
              <div className="composer-inner">
                <ReviewLaunch onDismiss={() => setError(null)} />
                {error || checkoutError || modelDefaults.error ? (
                  <p className="field-error composer-error" role="alert">
                    {error ?? checkoutError ?? modelDefaults.error}
                    {checkoutError ? <button type="button" onClick={reloadCheckout}>Retry</button> : modelDefaults.error ? <button type="button" onClick={modelDefaults.reload}>Retry</button> : null}
                  </p>
                ) : null}
                {draftCrew.setupBanner}
                {activeFallback && engine ? (
                  <DraftFallbackBanner
                    engineName={engine.name}
                    fallback={activeFallback}
                    onUseDefault={() => { focusAfterFallback(); setChoice(activeFallback.defaultSelection); }}
                    onDismiss={() => { focusAfterFallback(); setDismissedFallback(fallbackKey); }}
                  />
                ) : null}
                {pasteGuard.hasPending ? <PasteKeyReview guard={pasteGuard} /> : null}
                <LiveVoiceCallOverlay projectId={project?.id} />
                <LiveVoiceHeader />
                <div className="composer-box" data-chat-drop={JSON.stringify([DRAFT_KEY, target, draftCrew.mode])}>
                  {snapshot.capturing ? <SnapshotCapturingChip onCancel={snapshot.cancel} /> : null}
                  {snapShots.map((shot, index) => (
                    <SnapshotDraftChip
                      key={shot.key}
                      chipRef={snapshotRemoveFocus.bind(shot.key)}
                      name={shot.name}
                      preview={shot.preview}
                      source={shot.source as SnapShotSource}
                      onRemove={() => dropSnapshot(shot.key, shot.captureId, index)}
                      onRemoveText={() => removeSnapshotText(shot.key)}
                    />
                  ))}
                  {files.length > 0 ? (
                    <ul className="attachment-strip" aria-label="Attachments">
                      {keyedFiles(files).map(({ file, key }, at) => (
                        <li key={key} data-photo={canDrawImageThumbnail(file) ? "" : undefined}>
                          {canDrawImageThumbnail(file) ? <DraftThumbnail file={file} /> : null}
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
                  {speechReview}
                  <ComposerDictationBar threadId={DRAFT_KEY} onInsertTranscript={insertDictatedTranscript} />
                  <ComposerVoiceTray setupOnly />
                  <textarea
                    ref={field}
                    rows={1}
                    value={prompt}
                    data-autofocus
                    aria-label="Message"
                    placeholder="Ask Orbyn…"
                    onChange={(event) => setPrompt(event.target.value)}
                    onPaste={(event) => {
                      if (pasteFiles(event, appendFiles, setError)) return;
                      const text = event.clipboardData?.getData?.("text/plain") ?? "";
                      if (text && pasteGuard.inspectPaste(text, { selectionStart: event.currentTarget.selectionStart ?? prompt.length, selectionEnd: event.currentTarget.selectionEnd ?? prompt.length, asAttachment: false })) {
                        event.preventDefault();
                      }
                    }}
                    onKeyDown={(event) => {
                      if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return;
                      const enterSends = sendShortcut === "enter" || (sendShortcut === "mod-enter-multiline" && !prompt.includes("\n"));
                      const mod = event.metaKey || event.ctrlKey;
                      // Where Enter sends, a modifier is the shell's rule to start in the background.
                      if (enterSends ? mod : !mod) return;
                      event.preventDefault();
                      event.stopPropagation();
                      if (!pasteGuard.hasPending) void submitDraft(false);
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
                          appendFiles(Array.from(event.target.files ?? []));
                          event.target.value = "";
                        }}
                      />
                      <IconButton label="Attach files" onClick={() => fileInput.current?.click()}><Paperclip size={16} aria-hidden /></IconButton>
                      {snapshot.button}
                      {draftCrew.modeToggle}
                    </span>
                    {draftCrew.setupBlocked ? null : engine ? (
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
                          setChoice(picked); setPrefs({ lastModel: picked });
                        }} />
                    ) : (
                      <span className="composer-control">
                        <Bot size={14} aria-hidden />
                        No engine
                      </span>
                    )}
                    <DraftComposerActions scopeId={DRAFT_KEY} showVoiceStart={!busy && !launchState && !missingAttachments && !prompt.trim() && files.length === 0 && snapShots.length === 0 && !pasteGuard.hasPending} dictateDisabled={pending || busy} voiceStartDisabled={accessPending || checkoutLoading || modelDefaults.loading || !!launchState} pasteBlocked={pasteGuard.hasPending} sendDisabled={pasteGuard.hasPending || pending || accessPending || missingAttachments || !!launchState || !prompt.trim() || busy || checkoutLoading || !!checkoutError || modelDefaults.loading || !!modelDefaults.error || !engine || draftCrew.isBlockedFor(prompt.trim())} onInsertTranscript={insertDictatedTranscript} onStartVoice={() => startDraftVoice({ project, engine, pickedModel, pickedEffort, extras, access, unmanaged, worktree, reused, baseBranch, busy, pending, accessPending, checkoutLoading, checkoutError, modelDefaults, draftCrew, untrusted, isActive: () => mounted.current, setBusy, setError, putThread, adoptLayout, setReused })} />
                  </div>
                </div>
                {naming ? <NamingBranch /> : null}
                <div className="composer-context">
                  {project ? (
                  <dl>
                    <DraftCheckoutFields git={project.is_git} checkoutButton={checkoutButton}
                      onChoose={(button) => open("checkout", button)} worktree={worktree} reused={reused}
                      branch={branch} setWorktree={setWorktree} baseBranch={baseBranch} setBaseBranch={setBaseBranch} />
                    {engine && !modelDefaults.error && !modelDefaults.loading && !draftCrew.setupBlocked ? <RepoStart project={project} engines={installed} engine={engine} model={pickedModel} effort={pickedEffort} options={extras} overridden={modelDefaults.overridden} access={access} crew={draftCrew} onModel={pickModel} onAccess={pickAccess} /> : null}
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
          trigger={menu.trigger}
          label={menu.kind}
          onClose={() => setMenu(null)}
          items={checkoutMenuItems({ worktree, reused, earlier, setWorktree, setReused })}
        />
      ) : null}</Presence>
      {picker && !busy && !launchState ? (
        <DraftProjectPicker
          projects={projects ?? []}
          current={project?.id ?? ""}
          anchor={picker}
          onClose={() => setPicker(null)}
          onPick={(next) => {
            if (next.id !== project?.id) { setReused(null); setBaseBranch(""); }
            setChosenProject(next.id);
            setPicker(null);
            field.current?.focus();
          }}
          onAdd={() => {
            setPicker(null);
            setPalette("add-draft-project");
          }}
        />
      ) : null}
    </div>
      </section>
    </div>
  );
}
