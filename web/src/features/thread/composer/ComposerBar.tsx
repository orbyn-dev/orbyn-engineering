import { ArrowUp, Archive, ListPlus, SlidersHorizontal, Square } from "lucide-react";
import type { ReactNode, RefObject } from "react";
import type { EngineStatus, ModelInfo, PermissionMode, Thread } from "../../../api/types";
import { isUnmanaged } from "../../../product/engines/unmanaged";
import type { StashedPrompt } from "../../../product/state/ui";
import { IconButton } from "../../../ui/controls";
import { AttachFilesButton } from "./attachments/AttachFilesButton";
import { ContextMeter } from "./view/ComposerExtras";
import { ACCESS, EffortTrigger, type AccessView, type useTraitsMenu } from "./chips/ComposerTraits";
import { toolbarModel } from "./composerConstants";
import { ModelPickerTrigger } from "./models/ModelPicker";
import "./composerBar.css";

/** The row under the field: attach, stash, model, effort, access and send or stop. */
export function ComposerBar({
  bar,
  followUp,
  filePicker,
  thread,
  engine,
  engineName,
  installed,
  model,
  draft,
  stashes,
  stashOpen,
  narrowBar,
  foldCrew = false,
  showOverflow = narrowBar,
  overflowOpen = false,
  contextMeter,
  showContext,
  access,
  accessView,
  busy,
  stopping,
  sending,
  canSend,
  serviceDown,
  traits,
  upload,
  setStashOpen,
  openOverflow,
  pickModel,
  stop,
  optionalActions,
  snapshotButton,
  voiceButton,
  modeToggle,
}: {
  followUp: "Decline and reply" | "Steer" | "Queue";
  bar: RefObject<HTMLDivElement | null>;
  filePicker: RefObject<HTMLInputElement | null>;
  thread: Thread;
  engine: EngineStatus | null;
  engineName: string;
  installed: EngineStatus[];
  model: ModelInfo | null;
  draft: string;
  stashes: StashedPrompt[];
  stashOpen: boolean;
  narrowBar: boolean;
  foldCrew?: boolean;
  showOverflow?: boolean;
  overflowOpen?: boolean;
  contextMeter: boolean;
  showContext: boolean;
  access: PermissionMode;
  accessView: AccessView;
  busy: boolean;
  stopping: boolean;
  sending: boolean;
  canSend: boolean;
  serviceDown: boolean;
  traits: Pick<ReturnType<typeof useTraitsMenu>, "openAt">;
  upload(files: FileList | File[] | null): void;
  setStashOpen(open: boolean): void;
  openOverflow(element: HTMLElement): void;
  pickModel(next: { engine: string; model: string | null }): Promise<void>;
  stop(): Promise<void>;
  /** Optional bar action contributions rendered after Attach. */
  optionalActions?: ReactNode;
  /** The Snap Shot button, present only when the shell supports the feature and the setting is on. */
  snapshotButton?: ReactNode;
  /** The Streaming Voice mic button for Talk to Chief of Staff. */
  voiceButton?: ReactNode;
  /** Team | Solo reply scope toggle when Crew Preview is active. */
  modeToggle?: ReactNode;
}) {
  const AccessIcon = ACCESS[access].icon;
  const unmanaged = isUnmanaged(engine);
  return (
    <div ref={bar} className="composer-bar" data-fold-crew={foldCrew || undefined}>
      <AttachFilesButton filePicker={filePicker} onPick={upload} />
      {optionalActions}
      {snapshotButton}
      {voiceButton}
      {modeToggle}
      {stashes.length > 0 ? (
        <button
          type="button"
          className="composer-control"
          aria-label={`${stashes.length} stashed prompts`}
          onClick={() => setStashOpen(!stashOpen)}
        >
          <Archive size={14} aria-hidden />
          <span>{stashes.length}</span>
        </button>
      ) : null}
      <span className="composer-spacer" />
      {contextMeter ? <ContextMeter threadId={thread.id} disabled={busy} /> : null}
      {showOverflow ? (
        <IconButton
          label="Composer controls"
          aria-haspopup="menu"
          aria-expanded={overflowOpen}
          onClick={(event) => openOverflow(event.currentTarget)}
        >
          <SlidersHorizontal size={16} aria-hidden />
        </IconButton>
      ) : null}
      <span className="composer-controls" data-folded={narrowBar || undefined}>
      {engine ? (
        <ModelPickerTrigger
          engines={installed}
          selected={{ engine: thread.engine, model: thread.model }}
          disabled={busy}
          onPick={(next) => void pickModel(next)}
        />
      ) : (
        <span className="composer-control">{toolbarModel(thread.model ?? engineName)}</span>
      )}
      <EffortTrigger
        model={model}
        effort={thread.effort ?? null}
        extras={thread.options}
        access={unmanaged ? null : access}
        accessLabel={accessView.label}
        disabled={busy}
        onOpen={(element) => traits.openAt(element, false)}
      />
      {!showContext && !unmanaged ? (
        <button
          type="button"
          className="composer-control composer-access"
          aria-haspopup="menu"
          aria-label={`Permissions: ${accessView.label}`}
          title={accessView.locked ?? undefined}
          data-dimmed={accessView.dimmed || undefined}
          disabled={busy || !thread.lifecycle || !!accessView.locked}
          onClick={(event) => traits.openAt(event.currentTarget, true)}
        >
          <AccessIcon size={14} aria-hidden />
          <span>{accessView.label}</span>
        </button>
      ) : null}
      </span>
      {busy ? (
        <button
          type="button"
          className="send-btn stop-btn"
          aria-label="Stop"
          title={stopping ? "Stopping run…" : "Stop this run"}
          aria-busy={stopping || undefined}
          disabled={stopping || serviceDown}
          onClick={() => void stop()}
        >
          <Square size={12} fill="currentColor" aria-hidden />
        </button>
      ) : null}
      {!busy || draft.trim() || canSend ? (
        <button
          type="submit"
          className={busy ? "send-btn queue-btn" : "send-btn"}
          title={busy ? followUp : "Send"}
          aria-label={serviceDown ? "Send, unavailable" : busy ? followUp : "Send"}
          aria-busy={sending || undefined}
          disabled={!canSend}
        >
          {busy && followUp === "Queue" ? <ListPlus size={17} aria-hidden /> : <ArrowUp size={16} aria-hidden />}
        </button>
      ) : null}
    </div>
  );
}
