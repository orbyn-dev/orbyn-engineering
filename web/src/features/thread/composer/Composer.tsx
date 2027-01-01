import { useSmartDictation, ComposerDictationBar, ComposerVoiceTray, LiveVoiceCallOverlay, LiveVoiceHeader } from "../../voice";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
  type RefObject,
} from "react";
import type { EngineStatus, Thread } from "../../../api/types";
import { useAsync } from "../../../lib/useAsync";
import { useLayoutWidth } from "../../../lib/useLayout";
import { charactersOver, promptWithChips } from "../../../product/composer/composerContext";
import type { ContributionEntry } from "../../../product/contributions/registry";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useConnectionKind } from "../../../product/state/connection";
import { useDraftStore } from "../../../product/state/draftStore";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { useHostLine } from "../../enginehost";
import { useCompacting } from "../useCompacting";
import { api } from "../api";
import { useComposerCrew } from "../crew/useComposerCrew";
import { useCrewGoalEntry } from "../crew/useCrewGoalEntry";
import { HarnessStatusStrip } from "../harness/HarnessStatusStrip";
import { useHarnessChatStatus } from "../harness/harnessStatus";
import { ComposerBar } from "./ComposerBar";
import { appendRoutinePrompt } from "./menu/composerQuickActions";
import { ComposerContext } from "./ComposerContext";
import { ComposerField, composerHelpText, pendingDeclineNotice } from "./ComposerField";
import {
  ComposerActionContributions,
  type ComposerActionContributionProps,
} from "./contributions/composerActionContributions";
import { ConfirmDialog } from "../../../ui/Dialog";
import { useAttachments } from "./attachments/useAttachments";
import { useComposerSnapshot } from "./attachments/useComposerSnapshot";
import { NO_CHIPS, NO_STASHES, STYLED_CHARS, sizeComposerField } from "./composerConstants";
import { useEngineGate } from "./engine/useEngineGate";
import { SuggestionPopover } from "./input/MentionMenu";
import { openFenceAt } from "./input/composerCodeBlock";
import { LARGE_PASTE_BYTES, promptHistory, type RecallPosition } from "./input/composerInput";
import { handleComposerKey } from "./input/composerKeys";
import { composerMarkup } from "./input/composerMarkup";
import { handleComposerPaste } from "./input/composerPaste";
import { useComposerDrop } from "./input/useComposerDrop";
import { detectApiKeys, PasteKeyReview, usePasteKeyGuard } from "./pasteGuard";
import { ComposerSecretBanner } from "./secretGuard/ComposerSecretBanner";
import { scanComposerSecrets, vaultComposerSecrets } from "./secretGuard/composerSecretScan";
import { ComposerBannersStack } from "./view/ComposerBannersStack";
import { ComposerBoxShelf } from "./view/ComposerBoxShelf";
import { useComposerControls } from "./view/useComposerControls";
import { useComposerSend } from "./view/useComposerSend";
import { useComposerSuggestions } from "./view/useComposerSuggestions";
import { useQueueReload } from "./view/useQueueReload";
import { useStash } from "./view/useStash";
import { useStopRun } from "./view/useStopRun";

const savedSelections = new Map<string, { start: number; end: number; scroll: number }>();

export function Composer({
  thread,
  engine,
  beforeSend,
  onSendFailed,
  showContext,
  side: inSidePanel = false,
  keepSession = false,
  fieldRef,
  actionContributions,
}: {
  thread: Thread;
  engine: EngineStatus | null;
  /** Runs first and may hold the send, as the hero transition does. */
  beforeSend?(): Promise<void>;
  onSendFailed?(): void;
  /** The checkout, branch and access row, shown when nothing else carries them. */
  showContext: boolean;
  /** This composer belongs to a side chat in the panel. */
  side?: boolean;
  /** Main Chat unmounts when entering Code. Keep unsent files and the editing range in memory. */
  keepSession?: boolean;
  fieldRef?: RefObject<HTMLTextAreaElement | null>;
  /** Optional override for composer bar action contributions (primarily for tests). */
  actionContributions?: readonly ContributionEntry<ComposerActionContributionProps>[];
}) {
  const side = inSidePanel || thread.lifecycle?.relation === "side_chat";
  const draft = useUi((state) => state.drafts[thread.id] ?? "");
  const setDraft = useUi((state) => state.setDraft);
  const defaultSteer = useUi((state) => state.followUpBehavior === "steer");
  const sendShortcut = useUi((state) => state.sendShortcut);
  const persistentContext = useUi((state) => state.persistentComposerContext);
  const contextMeter = useUi((state) => state.contextMeter);
  const stashes = useUi((state) => state.stashes[thread.id] ?? NO_STASHES);
  const layout = useLayoutWidth();
  const ownField = useRef<HTMLTextAreaElement>(null);
  const field = fieldRef ?? ownField;
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [caret, setCaret] = useState(0);
  const [recall, setRecall] = useState<RecallPosition | null>(null);
  const [limitsOpen, setLimitsOpen] = useState(false);
  const [editingQueue, setEditingQueue] = useState(false);
  const editingQueueRef = useRef(false);
  const reorderingQueueRef = useRef(false);
  const [steeringQueue, setSteeringQueue] = useState(false);
  const steeringQueueRef = useRef(false);
  const steerTokenRef = useRef(0);
  const shiftPaste = useRef(false);
  const caretAfterEdit = useRef<number | null>(null);
  /** Where a kept selection ends after an edit; null collapses it to the caret. */
  const selectionEndAfterEdit = useRef<number | null>(null);
  const mirror = useRef<HTMLDivElement>(null);

  const session = keepSession ? JSON.stringify([thread.project_id, thread.id]) : undefined;
  const { attachments, setAttachments, getAttachments, filePicker, uploading, startUpload, upload, cancel } = useAttachments(thread, setError, session);
  const { flow: snapshot, removeText: removeSnapshotText } = useComposerSnapshot(thread, setAttachments, field, side);
  const { transcripts, take, boxProps, layer } = useComposerDrop(thread, upload, (mentioned) => {
    setDraft(thread.id, `${draft.trimEnd()}${draft.trim() ? " " : ""}@${mentioned} `);
    field.current?.focus();
  });

  const chips = useComposerChips((state) => state.chips[thread.id] ?? NO_CHIPS);
  const addChips = useComposerChips((state) => state.addMany);
  const log = useThreadLogs((state) => state.logs[thread.id]);
  const history = useMemo(() => promptHistory(log?.items ?? []), [log]);
  const { stopping, stoppedRun, stop } = useStopRun(thread, setError);
  const busy = thread.active_run !== null;
  const hasSnapshots = attachments.some((file) => file.snapshot);
  const canSteer = engine?.capabilities.steer === true && !hasSnapshots;
  const crew = useComposerCrew(thread, side, busy, setError);
  const gate = useEngineGate(thread, engine, setError);
  const outbound = useMemo(() => promptWithChips(draft, chips), [draft, chips]);
  const overBy = charactersOver(outbound);
  const styled = useMemo(() => (draft && draft.length <= STYLED_CHARS ? composerMarkup(draft) : null), [draft]);
  const fence = openFenceAt(draft, caret);
  const secretFindings = useMemo(() => scanComposerSecrets(draft), [draft]);
  const [dismissedByThread, setDismissedByThread] = useState<Map<string, ReadonlySet<string>>>(() => new Map());
  const activeDismissedIds = dismissedByThread.get(thread.id) ?? null;
  const visibleSecretFindings = useMemo(
    () =>
      activeDismissedIds
        ? secretFindings.filter((item) => !activeDismissedIds.has(item.id))
        : secretFindings,
    [activeDismissedIds, secretFindings],
  );
  useEffect(() => {
    setDismissedByThread((prev) => {
      const currentSet = prev.get(thread.id);
      if (!currentSet || currentSet.size === 0) return prev;
      const presentIds = new Set(secretFindings.map((item) => item.id));
      let changed = false;
      const retained = new Set<string>();
      for (const id of currentSet) {
        if (presentIds.has(id)) retained.add(id);
        else changed = true;
      }
      if (!changed) return prev;
      const next = new Map(prev);
      if (retained.size === 0) next.delete(thread.id);
      else next.set(thread.id, retained);
      return next;
    });
  }, [secretFindings, thread.id]);
  const vaultAllSecrets = useCallback(() => {
    const current = useUi.getState().drafts[thread.id] ?? "";
    const currentFindings = scanComposerSecrets(current);
    const toVault = activeDismissedIds
      ? currentFindings.filter((item) => !activeDismissedIds.has(item.id))
      : currentFindings;
    if (toVault.length === 0) return;
    setDraft(thread.id, vaultComposerSecrets(current, toVault));
    field.current?.focus();
  }, [activeDismissedIds, field, setDraft, thread.id]);
  const dismissSecretBanner = useCallback(() => {
    setDismissedByThread((prev) => {
      const next = new Map(prev);
      const merged = new Set(prev.get(thread.id));
      for (const item of visibleSecretFindings) merged.add(item.id);
      next.set(thread.id, merged);
      return next;
    });
    field.current?.focus();
  }, [field, thread.id, visibleSecretFindings]);
  const pasteGuard = usePasteKeyGuard({
    scopeKey: thread.id,
    fieldRef: field,
    onCommit: ({ text, selectionStart, selectionEnd, asAttachment }) => {
      if (asAttachment && text.length >= LARGE_PASTE_BYTES) {
        upload([new File([text], "pasted-text.txt", { type: "text/plain" })]);
        return;
      }
      if (!text) return;
      const reviewedSpans = detectApiKeys(text);
      const keptFindings =
        reviewedSpans.length > 0
          ? scanComposerSecrets(text).filter((finding) =>
              reviewedSpans.some((span) => finding.start < span.end && finding.end > span.start),
            )
          : [];
      if (keptFindings.length > 0) {
        setDismissedByThread((prev) => {
          const next = new Map(prev);
          const merged = new Set(prev.get(thread.id));
          for (const item of keptFindings) merged.add(item.id);
          next.set(thread.id, merged);
          return next;
        });
      }
      const current = useUi.getState().drafts[thread.id] ?? "";
      const start = Math.max(0, Math.min(selectionStart, current.length));
      const end = Math.max(start, Math.min(selectionEnd, current.length));
      setDraft(thread.id, `${current.slice(0, start)}${text}${current.slice(end)}`);
      caretAfterEdit.current = start + text.length;
    },
  });

  // The draft is kept while the Orbyn service does not answer, and sending waits for it.
  const serviceDown = useConnectionKind() !== null;
  const compacting = useCompacting(thread);
  const approvals = useWorkspace((state) => state.approvals.data);
  const pendingHere = useMemo(() => (approvals ?? []).filter((a) => a.thread_id === thread.id), [approvals, thread.id]);
  const hasTypedDraft = draft.trim() !== "";
  const pendingDraft = { hasTypedDraft, chips, hasSnapshots, hasFiles: attachments.some((f) => !f.snapshot) || uploading, hasTranscripts: transcripts.ids.length > 0 || transcripts.reading, steering: busy && canSteer && defaultSteer && !(thread.engine === "orbyn-harness" && attachments.length > 0) };
  const ready = outbound !== "" && (pendingHere.length !== 1 || hasTypedDraft) && !sending && !uploading && !transcripts.reading && overBy === 0 && !serviceDown && !compacting && !pasteGuard.hasPending;
  const hostLine = useHostLine(thread.engine, engine?.name ?? thread.engine, engine?.instance_of);
  const harness = useHarnessChatStatus(thread, engine, error);
  const harnessDisabled = harness?.status.disabled === true;
  const canSend = ready && !gate.noticeOpen && !gate.refused && !hostLine.sendBlocked && !harnessDisabled;
  const queue = useAsync(`queue:${thread.id}`, (signal) => api.queue(thread.id, signal));
  const reloadQueue = queue.reload;
  const runId = thread.active_run?.id ?? null;
  useQueueReload(thread.id, runId, reloadQueue);
  const goal = useCrewGoalEntry({
    thread, draft, teamReady: crew.teamReady, bots: crew.mentionBots, sending, setSending, beforeSend, onSendFailed, setError,
    waiting: busy || pendingHere.length > 0 || compacting,
    hasContext: Boolean(chips.length || attachments.length || transcripts.ids.length || uploading || transcripts.reading),
    offline: Boolean(serviceDown || hostLine.sendBlocked || gate.noticeOpen || gate.refused || harnessDisabled),
  });

  const { runLocal, send } = useComposerSend({
    inheritedModel: harness?.inheritedModel,
    thread, engine, side, draft, chips, busy, canSteer, ready, canSend, serviceDown, compacting, hostSendBlocked: hostLine.sendBlocked || harnessDisabled,
    pendingHere, attachments, setAttachments, getAttachments, transcripts, routeChannelPost: crew.routeChannelPost, gate,
    snapshotMode: side || thread.scratch || !thread.project_id ? undefined : crew.crewEnabled ? crew.mode : "solo",
    openGoal: goal.open, beforeSend, onSendFailed, reloadQueue, setSending, setError, setRecall, setLimitsOpen,
  });

  const suggestions = useComposerSuggestions({
    thread, draft, caret, crewMode: crew.mode, mentionBots: crew.mentionBots, caretAfterEdit, setCaret, runLocal,
  });

  useLayoutEffect(() => {
    const element = field.current;
    if (!element) return;
    sizeComposerField(element, Boolean(draft));
    // Before the next paint, so a key pressed right after lands at the caret.
    if (caretAfterEdit.current !== null) {
      element.setSelectionRange(caretAfterEdit.current, selectionEndAfterEdit.current ?? caretAfterEdit.current);
    }
    caretAfterEdit.current = null;
    selectionEndAfterEdit.current = null;
    if (mirror.current) mirror.current.scrollTop = element.scrollTop;
  }, [draft, field]);

  useLayoutEffect(() => {
    const element = field.current;
    if (!session || !element) return;
    const saved = savedSelections.get(session);
    if (saved) {
      savedSelections.delete(session);
      element.setSelectionRange(saved.start, saved.end);
      element.scrollTop = saved.scroll;
      if (mirror.current) mirror.current.scrollTop = saved.scroll;
    }
    return () => {
      if (!element.value) return;
      savedSelections.set(session, { start: element.selectionStart, end: element.selectionEnd, scroll: element.scrollTop });
    };
  }, [field, session]);

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) =>
    handleComposerKey(event, {
      thread,
      draft,
      menuOpen: suggestions.menuOpen,
      suggestOpen: suggestions.suggestOpen,
      matches: suggestions.matches,
      active: suggestions.active,
      history,
      recall,
      busy,
      sendShortcut,
      shiftPaste,
      caretAfterEdit,
      selectionEndAfterEdit,
      setHighlight: suggestions.setHighlight,
      setMenuDismissed: suggestions.setMenuDismissed,
      setRecall,
      setDraft,
      pick: suggestions.pick,
      send,
    });

  const onPaste = (event: ClipboardEvent<HTMLTextAreaElement>) =>
    handleComposerPaste(event, {
      thread,
      shiftPaste,
      addChips,
      upload,
      setError,
      onTextPaste: (text, { asAttachment }) =>
        pasteGuard.inspectPaste(text, {
          selectionStart: event.currentTarget.selectionStart ?? draft.length,
          selectionEnd: event.currentTarget.selectionEnd ?? draft.length,
          asAttachment,
        }),
    });

  const droppedHere = useDraftStore((state) => state.dropped[thread.id]);
  useEffect(() => {
    if (!droppedHere) return;
    const files = useDraftStore.getState().takeDropped(thread.id);
    // After this commit: in StrictMode the mount is undone and redone at once, which would abort a transcript read started here.
    queueMicrotask(() => take(files));
  }, [droppedHere, thread.id, take]);

  const { stashOpen, setStashOpen, stash, dropStash, restoreStash } = useStash({
    thread,
    draft,
    stashes,
    field,
    setDraft,
  });

  useEffect(() => {
    editingQueueRef.current = false;
    setEditingQueue(false);
    reorderingQueueRef.current = false;
    steeringQueueRef.current = false;
    steerTokenRef.current += 1;
    setSteeringQueue(false);
  }, [thread.id]);

  const setEditing = useCallback((active: boolean) => {
    editingQueueRef.current = active;
    setEditingQueue(active);
  }, []);

  const setReordering = useCallback((active: boolean) => {
    reorderingQueueRef.current = active;
  }, []);

  const isEditingQueue = useCallback(() => editingQueueRef.current, []);
  const isReorderingQueue = useCallback(() => reorderingQueueRef.current, []);
  const isSteeringQueue = useCallback(() => steeringQueueRef.current, []);

  const acquireSteerQueue = useCallback((): (() => void) | null => {
    if (editingQueueRef.current || steeringQueueRef.current || reorderingQueueRef.current) return null;
    steeringQueueRef.current = true;
    const token = ++steerTokenRef.current;
    setSteeringQueue(true);
    let released = false;
    return () => {
      if (released) return;
      released = true;
      if (steerTokenRef.current === token) {
        steeringQueueRef.current = false;
        setSteeringQueue(false);
      }
    };
  }, []);

  const controls = useComposerControls({
    inheritedModel: harness?.inheritedModel,
    side: inSidePanel,
    thread,
    engine,
    busy,
    serviceDown,
    canSteer,
    canSend,
    gateRefused: gate.refused,
    editingQueue,
    steeringQueue,
    isEditingQueue,
    isReorderingQueue,
    isSteeringQueue,
    acquireSteerQueue,
    field,
    queued: queue.data,
    stash,
    send,
    stop,
    reloadQueue,
    setError,
  });

  const actionProps = useMemo<ComposerActionContributionProps>(
    () => ({
      threadId: thread.id,
      projectId: thread.project_id,
      busy,
      serviceDown,
      snapshotButton: snapshot.button,
      crewModeToggle: crew.modeToggle,
      crewActions: crew.crewActions,
    }),
    [thread.id, thread.project_id, busy, serviceDown, snapshot.button, crew.modeToggle, crew.crewActions],
  );

  const { insertDictatedTranscript, speechReview } = useSmartDictation({
    id: thread.id, project: thread.project_id, engine: thread.engine, model: thread.model, field, caret: caretAfterEdit,
  });

  return (
    <>
      <form
        className="composer"
        onSubmit={(event) => {
          event.preventDefault();
          if (!goal.dialog) void send();
        }}
      >
        <div className="composer-inner">
          <ComposerBannersStack
            thread={thread}
            engine={engine}
            error={error}
            busy={busy}
            canSteer={canSteer}
            runId={runId}
            stoppedRun={stoppedRun}
            queued={queue.data ?? []}
            side={side}
            stashes={stashes}
            stashOpen={stashOpen}
            limitsOpen={limitsOpen}
            hostLine={hostLine.line}
            gateCards={gate.cards(() => void send("default", true), () => send("default", true, true))}
            harnessBanner={harness ? <HarnessStatusStrip status={harness.status} loading={harness.loading} /> : null}
            crewSetupBanner={crew.setupBanner}
            pasteReview={pasteGuard.hasPending ? <PasteKeyReview guard={pasteGuard} /> : null}
            secretBanner={
              !pasteGuard.hasPending && visibleSecretFindings.length > 0 ? (
                <ComposerSecretBanner
                  findings={visibleSecretFindings}
                  onVaultAll={vaultAllSecrets}
                  onDismiss={dismissSecretBanner}
                />
              ) : null
            }
            onReloadQueue={reloadQueue}
            onQueueSaved={(saved) => {
              const current = queue.data;
              if (current?.some((item) => item.id === saved.id)) {
                queue.setData(current.map((item) => item.id === saved.id ? { ...item, prompt: saved.prompt } : item));
              }
            }}
            onQueueReordered={(items) => queue.setData(items)}
            onQueueClose={() => field.current?.focus()}
            steeringQueue={steeringQueue}
            isSteeringQueue={isSteeringQueue}
            acquireSteerQueue={acquireSteerQueue}
            onEditingQueueChange={setEditing}
            onReorderingQueueChange={setReordering}
            onCloseLimits={() => setLimitsOpen(false)}
            onRestoreStash={restoreStash}
            onDeleteStash={dropStash}
            onCloseStash={() => setStashOpen(false)}
          />
          <LiveVoiceCallOverlay threadId={thread.id} projectId={thread.project_id} />
          <LiveVoiceHeader threadId={thread.id} />
          <div className="composer-box" data-chat-drop={side ? undefined : JSON.stringify([thread.id, thread.project_id, crew.mode])} {...boxProps}>
            <SuggestionPopover
              listboxId={suggestions.suggestId}
              trigger={suggestions.trigger}
              status={suggestions.status}
              matches={suggestions.matches}
              active={suggestions.active}
              onHighlight={suggestions.setHighlight}
              onPick={suggestions.pick}
            />
            <ComposerBoxShelf
              thread={thread} fieldRef={field}
              draft={draft}
              chips={chips}
              layer={layer}
              fence={fence}
              snapshotCapturing={snapshot.capturing}
              attachments={attachments}
              overBy={overBy}
              pendingNotice={pendingDeclineNotice(pendingHere.length, Boolean(engine?.capabilities.decline_feedback), pendingDraft)}
              voiceShelf={
                <>
                  {speechReview}
                  <ComposerDictationBar threadId={thread.id} onInsertTranscript={insertDictatedTranscript} />
                  <ComposerVoiceTray threadId={thread.id} setupOnly />
                </>
              }
              onSetDraft={setDraft}
              onCancelSnapshot={snapshot.cancel}
              setAttachments={setAttachments}
              startUpload={startUpload}
              cancelUpload={cancel}
              onRemoveSnapshotText={removeSnapshotText}
            />
            <span id={thread.lifecycle?.relation === "side_chat" ? "side-composer-help" : "composer-help"} className="sr-only">
              {composerHelpText(pendingHere.length, Boolean(engine?.capabilities.decline_feedback), pendingDraft)}
            </span>
            <ComposerBar
              followUp={pendingHere.length > 1 ? "Review pending requests" : pendingHere.length === 1 ? "Decline and reply" : defaultSteer && canSteer ? "Steer" : "Queue"}
              field={
                <ComposerField
                  field={field}
                  mirror={mirror}
                  thread={thread}
                  engine={engine}
                  draft={draft}
                  styled={styled}
                  layout={layout}
                  compacting={compacting}
                  serviceDown={serviceDown}
                  pendingHere={pendingHere}
                  suggestOpen={suggestions.suggestOpen}
                  listboxId={suggestions.suggestId}
                  activeOptionId={suggestions.activeOptionId}
                  setDraft={setDraft}
                  setCaret={setCaret}
                  setHighlight={suggestions.setHighlight}
                  setMenuDismissed={suggestions.setMenuDismissed}
                  onKeyDown={onKeyDown}
                  onPaste={onPaste}
                />
              }
              fieldRef={field}
              filePicker={filePicker}
              thread={thread}
              engine={engine}
              engineName={controls.engineName}
              installed={controls.installed}
              model={controls.model}
              draft={draft}
              stashes={stashes}
              stashOpen={stashOpen}
              contextMeter={contextMeter}
              accessView={controls.accessView}
              busy={busy}
              stopping={stopping}
              sending={sending}
              canSend={canSend}
              hasPendingAttachments={attachments.length > 0 || chips.length > 0 || uploading || transcripts.reading || transcripts.ids.length > 0}
              pasteReviewBlocked={pasteGuard.hasPending}
              serviceDown={serviceDown}
              effortShown={controls.effortShown}
              effortLevel={controls.effortLevel}
              traits={controls.traits}
              plus={controls.plus}
              upload={upload}
              setStashOpen={setStashOpen}
              pickModel={controls.pickModel}
              stop={stop}
              onInsertTranscript={insertDictatedTranscript}
              onCreateRoutine={() => {
                setDraft(thread.id, appendRoutinePrompt(useUi.getState().drafts[thread.id] ?? ""));
                field.current?.focus();
              }}
              optionalActions={
                <ComposerActionContributions
                  props={actionProps}
                  resetKey={thread.id}
                  entries={actionContributions}
                />
              }
            />
          </div>
          <ComposerContext
            thread={thread}
            hidden={!showContext && !persistentContext && (!controls.unmanaged || side)}
            branch={controls.branch}
            branchPending={controls.branchPending}
            engine={engine}
            access={controls.access}
            accessView={controls.accessView}
            busy={busy}
            traits={controls.traits}
          />
          {controls.traits.menu}
          {controls.effortReset && <ConfirmDialog {...controls.effortReset} />}
        </div>
      </form>
      {goal.dialog}
    </>
  );
}
