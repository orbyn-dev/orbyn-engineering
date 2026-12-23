import { ArrowUp, ListPlus, Plus, Square } from "lucide-react";
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type MutableRefObject, type ReactNode, type RefObject } from "react";
import type { EngineStatus, ModelInfo, Thread } from "../../../api/types";
import { isUnmanaged } from "../../../product/engines/unmanaged";
import { UnmanagedLabel } from "../../../product/engines/UnmanagedLabel";
import { shortModelName } from "../../../product/state/modelStore";
import { useCommand } from "../../../product/shell/shortcuts";
import type { StashedPrompt } from "../../../product/state/ui";
import { Presence } from "../../../ui/Presence";
import { ComposerPlusMenu } from "./menu/ComposerPlusMenu";
import { ContextMeter } from "./view/ComposerExtras";
import type { AccessView, useTraitsMenu } from "./chips/ComposerTraits";
import { toolbarModel } from "./composerConstants";
import { ModelPopover } from "./models/ModelPicker";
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
  optionalActions,
  openModelRef,
  onModelPickerOpenChange,
}: {
  followUp: "Decline and reply" | "Steer" | "Queue";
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
  pasteReviewBlocked?: boolean;
  serviceDown: boolean;
  effortShown: boolean;
  effortLevel: { label: string } | null;
  traits: Pick<ReturnType<typeof useTraitsMenu>, "openAt">;
  plus: RefObject<HTMLButtonElement | null>;
  upload(files: FileList | File[] | null): void;
  setStashOpen(open: boolean): void;
  pickModel(next: { engine: string; model: string | null }): Promise<void>;
  stop(): Promise<void>;
  /** The action contributions, rendered through the contribution host inside the + menu. */
  optionalActions?: ReactNode;
  /** Exposes the model-picker opener for external triggers such as the quiet composer footer. */
  openModelRef?: MutableRefObject<((trigger: HTMLElement) => void) | null>;
  onModelPickerOpenChange?: (open: boolean) => void;
}) {
  const menuId = useId();
  const menuRef = useRef<HTMLDivElement>(null);
  const stopButtonRef = useRef<HTMLButtonElement>(null);
  const stopFocusedRef = useRef(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [modelPicker, setModelPicker] = useState<{ anchor: DOMRect; trigger: HTMLElement } | null>(null);
  const unmanaged = isUnmanaged(engine);
  const raw = model?.label ?? thread.model;
  const modelValue = toolbarModel(raw ? shortModelName(raw) : engineName);
  const stopDisabled = stopping || serviceDown;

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
    const anchor = plus.current;
    if (!anchor || busy || !engine || anchor.closest("[data-side-chat]")) return false;
    setMenuOpen(false);
    setModelPicker((current) => current ? null : { anchor: anchor.getBoundingClientRect(), trigger: anchor });
  });

  const openModel = useCallback((trigger: HTMLElement) => {
    const target = trigger.closest("[hidden]") ? plus.current : trigger;
    if (!target || busy || !engine) return;
    if (!menuRef.current?.contains(trigger)) setMenuOpen(false);
    setModelPicker((current) => current?.trigger === target ? null : { anchor: target.getBoundingClientRect(), trigger: target });
  }, [busy, engine, plus]);

  useEffect(() => {
    if (!openModelRef) return;
    openModelRef.current = openModel;
    return () => {
      if (openModelRef.current === openModel) openModelRef.current = null;
    };
  }, [openModel, openModelRef]);

  useEffect(() => {
    onModelPickerOpenChange?.(modelPicker !== null);
  }, [modelPicker, onModelPickerOpenChange]);

  return (
    <>
      <input
        ref={filePicker}
        type="file"
        multiple
        hidden
        aria-label="Attach files"
        onChange={(event) => upload(event.target.files)}
      />
      <div className="composer-pill">
        <button
          ref={plus}
          type="button"
          className={menuOpen ? "composer-pill-btn open" : "composer-pill-btn"}
          aria-label="Composer actions"
          title="Composer actions"
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          aria-controls={menuId}
          onClick={() => setMenuOpen((open) => !open)}
        >
          <Plus size={16} aria-hidden />
        </button>
        {field}
        <span className="composer-pill-actions">
          {contextMeter ? <ContextMeter threadId={thread.id} disabled={busy} /> : null}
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
          {!busy || draft.trim() || canSend || pasteReviewBlocked ? (
            <button
              type="submit"
              className={busy ? "send-btn queue-btn" : "send-btn"}
              title={pasteReviewBlocked ? "Review keys before sending" : busy ? followUp : "Send"}
              aria-label={
                pasteReviewBlocked
                  ? "Send blocked until keys reviewed"
                  : serviceDown
                    ? "Send, unavailable"
                    : busy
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
      <ComposerPlusMenu
        id={menuId}
        open={menuOpen}
        panelRef={menuRef}
        trigger={() => plus.current}
        onClose={() => setMenuOpen(false)}
        onAttach={() => filePicker.current?.click()}
        modelValue={modelValue}
        modelTitle={raw || modelValue}
        modelDisabled={!engine || busy}
        modelOpen={modelPicker !== null}
        modelNote={<UnmanagedLabel engine={engine} />}
        onOpenModel={openModel}
        effortLabel={effortShown ? effortLevel?.label ?? "Default" : null}
        effortDisabled={busy}
        onOpenEffort={(trigger) => traits.openAt(trigger, false)}
        access={unmanaged ? null : {
          label: accessView.label,
          disabled: busy || !thread.lifecycle || !!accessView.locked,
          locked: accessView.locked,
          dimmed: accessView.dimmed,
        }}
        onOpenAccess={(trigger) => traits.openAt(trigger, true)}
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
