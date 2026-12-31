import { ArrowUp, ChevronDown, ListPlus, Plus, Square } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import type { EngineStatus, ModelInfo, Thread } from "../../../api/types";
import { isOrbynHarnessEngine, parseHarnessModel } from "../../../product/engines/harnessModel";
import { isUnmanaged } from "../../../product/engines/unmanaged";
import { UnmanagedLabel } from "../../../product/engines/UnmanagedLabel";
import { shortModelName } from "../../../product/state/modelStore";
import { useCommand } from "../../../product/shell/shortcuts";
import type { StashedPrompt } from "../../../product/state/ui";
import { Presence } from "../../../ui/Presence";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { ComposerDictateButton, ComposerStartVoiceButton } from "../../voice";
import { ComposerPlusMenu } from "./menu/ComposerPlusMenu";
import { ContextMeter } from "./view/ComposerExtras";
import type { AccessView, useTraitsMenu } from "./chips/ComposerTraits";
import { toolbarModel } from "./composerConstants";
import { ModelPopover } from "./models/ModelPicker";
import { usePromptHistory } from "./history/PromptHistory";
import "./composerBar.css";

/** The single composer pill: + menu, message field and send (or stop). */
export function ComposerBar({
  followUp,
  field,
  fieldRef,
  filePicker,
  thread,
  engine,
  engineName,
  installed,
  model,
  draft,
  stashes,
  stashOpen,
  contextMeter,
  accessView,
  busy,
  stopping,
  sending,
  canSend,
  hasPendingAttachments = false,
  pasteReviewBlocked = false,
  serviceDown,
  effortShown,
  effortLevel,
  traits,
  plus,
  upload,
  setStashOpen,
  pickModel,
  stop,
  onCreateRoutine,
  onInsertTranscript,
  optionalActions,
}: {
  followUp: "Review pending requests" | "Decline and reply" | "Steer" | "Queue";
  field: ReactNode;
  fieldRef: RefObject<HTMLTextAreaElement | null>;
  filePicker: RefObject<HTMLInputElement | null>;
  thread: Thread;
  engine: EngineStatus | null;
  engineName: string;
  installed: EngineStatus[];
  model: ModelInfo | null;
  draft: string;
  stashes: StashedPrompt[];
  stashOpen: boolean;
  contextMeter: boolean;
  accessView: AccessView;
  busy: boolean;
  stopping: boolean;
  sending: boolean;
  canSend: boolean;
  hasPendingAttachments?: boolean;
  pasteReviewBlocked?: boolean;
  serviceDown: boolean;
  effortShown: boolean;
  effortLevel: { label: string } | null;
  traits: Pick<ReturnType<typeof useTraitsMenu>, "openAt" | "close" | "isOpen">;
  plus: RefObject<HTMLButtonElement | null>;
  upload(files: FileList | File[] | null): void;
  setStashOpen(open: boolean): void;
  pickModel(next: { engine: string; model: string | null }): Promise<void>;
  stop(): Promise<void>;
  onCreateRoutine?(): void;
  onInsertTranscript?(text: string): void;
  /** The action contributions, rendered through the contribution host inside the + menu. */
  optionalActions?: ReactNode;
}) {
  const history = usePromptHistory(thread, fieldRef, draft);
  const menuId = useId();
  const menuRef = useRef<HTMLDivElement>(null);
  const modelButtonRef = useRef<HTMLButtonElement>(null);
  const stopButtonRef = useRef<HTMLButtonElement>(null);
  const stopFocusedRef = useRef(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [modelPicker, setModelPicker] = useState<{ anchor: DOMRect; trigger: HTMLElement } | null>(null);
  const unmanaged = isUnmanaged(engine);
  const harnessParsed = isOrbynHarnessEngine(thread.engine) && model ? parseHarnessModel(model) : null;
  const raw = harnessParsed ? harnessParsed.modelName : (model?.label ?? thread.model);
  const modelValue = toolbarModel(raw ? shortModelName(raw) : engineName);
  const stopDisabled = stopping || serviceDown;
  const showVoiceStart = !busy && !draft.trim() && !hasPendingAttachments && !pasteReviewBlocked;

  useEffect(() => {
    setMenuOpen(false);
    setModelPicker(null);
  }, [thread.id]);

  useLayoutEffect(() => {
    if (busy && !stopDisabled) return;
    if (!stopFocusedRef.current) return;
    stopFocusedRef.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === stopButtonRef.current) {
      fieldRef.current?.focus({ preventScroll: true });
    }
  }, [busy, stopDisabled, fieldRef]);

  useCommand("modelPicker.toggle", () => {
    const anchor = modelButtonRef.current ?? plus.current;
    if (!anchor || busy || !engine || anchor.closest("[data-side-chat]")) return false;
    setMenuOpen(false);
    traits.close();
    setModelPicker((current) => current ? null : { anchor: anchor.getBoundingClientRect(), trigger: anchor });
  });

  const openModel = (trigger: HTMLElement) => {
    const target = trigger.closest("[hidden]") ? plus.current : trigger;
    if (!target) return;
    traits.close();
    setModelPicker((current) => current?.trigger === target ? null : { anchor: target.getBoundingClientRect(), trigger: target });
  };

  return (
    <>
      <input
        ref={filePicker}
        type="file"
        multiple
        hidden
        aria-label="Attach files"
        onChange={(event) => {
          const files = Array.from(event.currentTarget.files ?? []);
          event.currentTarget.value = "";
          if (files.length > 0) upload(files);
        }}
      />
      <div className="composer-pill">
        {field}
        <div className="composer-pill-row">
          <button
            ref={plus}
            type="button"
            className={menuOpen ? "composer-pill-btn open" : "composer-pill-btn"}
            aria-label="Composer actions"
            title="Composer actions"
            aria-haspopup="menu"
            aria-expanded={menuOpen}
            aria-controls={menuId}
            onClick={() => {
              if (modelPicker || traits.isOpen) {
                setModelPicker(null);
                traits.close();
                setMenuOpen(false);
                return;
              }
              setMenuOpen((open) => !open);
            }}
          >
            <Plus size={16} aria-hidden />
          </button>
          <button
            ref={modelButtonRef}
            type="button"
            className="composer-control composer-model-chip"
            data-model-trigger=""
            aria-label={`Model: ${modelValue}`}
            title={raw && raw !== modelValue ? raw : undefined}
            aria-haspopup="dialog"
            aria-expanded={modelPicker?.trigger === modelButtonRef.current}
            disabled={!engine || busy}
            onClick={(event) => {
              setMenuOpen(false);
              openModel(event.currentTarget);
            }}
          >
            {harnessParsed?.profileName ? (
              <ProviderLogo provider={harnessParsed.brand} size={14} decorative />
            ) : engine ? (
              <ProviderLogo engine={engine} size={14} decorative />
            ) : null}
            <span>{modelValue}</span>
            <ChevronDown size={12} aria-hidden />
          </button>
          <span className="composer-pill-actions">
            {contextMeter ? <ContextMeter threadId={thread.id} disabled={busy} /> : null}
            {onInsertTranscript ? (
              <ComposerDictateButton
                threadId={thread.id}
                disabled={serviceDown}
                onInsertTranscript={onInsertTranscript}
              />
            ) : null}
            {busy ? (
              <button
                ref={stopButtonRef}
                type="button"
                className="send-btn stop-btn"
                aria-label="Stop"
                title={stopping ? "Stopping run…" : "Stop this run"}
                aria-busy={stopping || undefined}
                disabled={stopDisabled}
                onFocus={() => {
                  stopFocusedRef.current = true;
                }}
                onBlur={(event) => {
                  if (event.relatedTarget !== null) {
                    stopFocusedRef.current = false;
                    return;
                  }
                  queueMicrotask(() => {
                    const button = stopButtonRef.current;
                    if (button && !button.disabled && document.activeElement !== button) {
                      stopFocusedRef.current = false;
                    }
                  });
                }}
                onClick={() => {
                  stopFocusedRef.current = false;
                  fieldRef.current?.focus({ preventScroll: true });
                  void stop();
                }}
              >
                <Square size={12} fill="currentColor" aria-hidden />
              </button>
            ) : null}
            {showVoiceStart ? (
              <ComposerStartVoiceButton threadId={thread.id} disabled={serviceDown} />
            ) : !busy || draft.trim() || (followUp === "Decline and reply" && hasPendingAttachments) || canSend || pasteReviewBlocked ? (
              <button
                type="submit"
                className={busy ? "send-btn queue-btn" : "send-btn"}
                data-composer-action="send"
                title={
                  pasteReviewBlocked
                    ? "Review keys before sending"
                    : busy || followUp === "Decline and reply" || followUp === "Review pending requests"
                      ? followUp
                      : "Send"
                }
                aria-label={
                  pasteReviewBlocked
                    ? "Send blocked until keys reviewed"
                    : serviceDown
                      ? "Send, unavailable"
                      : busy || followUp === "Decline and reply" || followUp === "Review pending requests"
                        ? followUp
                        : "Send"
                }
                aria-busy={sending || undefined}
                disabled={!canSend || pasteReviewBlocked}
              >
                {busy && followUp === "Queue" ? <ListPlus size={17} aria-hidden /> : <ArrowUp size={16} aria-hidden />}
              </button>
            ) : null}
          </span>
        </div>
      </div>
      {history.dialog}
      <ComposerPlusMenu
        onSearchHistory={history.open}
        id={menuId}
        open={menuOpen}
        panelRef={menuRef}
        trigger={() => plus.current}
        onClose={() => setMenuOpen(false)}
        onAttach={() => filePicker.current?.click()}
        onCreateRoutine={onCreateRoutine}
        modelValue={modelValue}
        modelTitle={raw || modelValue}
        modelDisabled={!engine || busy}
        modelOpen={modelPicker?.trigger === plus.current}
        modelNote={<UnmanagedLabel engine={engine} />}
        onOpenModel={openModel}
        effortLabel={effortShown ? effortLevel?.label ?? "Default" : null}
        effortDisabled={busy}
        onOpenEffort={(trigger) => {
          setModelPicker(null);
          traits.openAt(trigger, false);
        }}
        access={unmanaged ? null : {
          label: accessView.label,
          disabled: busy || !thread.lifecycle || !!accessView.locked,
          locked: accessView.locked,
          dimmed: accessView.dimmed,
        }}
        onOpenAccess={(trigger) => {
          setModelPicker(null);
          traits.openAt(trigger, true);
        }}
        stashCount={stashes.length}
        onOpenStash={() => setStashOpen(!stashOpen)}
      >
        {optionalActions}
      </ComposerPlusMenu>
      <Presence>
        {modelPicker && engine ? (
          <ModelPopover
            engines={installed}
            selected={{ engine: thread.engine, model: model?.id ?? thread.model }}
            anchor={modelPicker.anchor}
            portalContainer={modelPicker.trigger.closest("dialog")}
            trigger={() => modelPicker.trigger}
            onPick={(next) => void pickModel(next)}
            onClose={() => setModelPicker(null)}
          />
        ) : null}
      </Presence>
    </>
  );
}
