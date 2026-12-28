import { Archive, BookOpen, Crosshair, Paperclip, Repeat, Search, ShieldCheck, SlidersHorizontal, Sparkles } from "lucide-react";
import { useEffect, type KeyboardEvent, type MouseEvent, type ReactNode, type RefObject } from "react";
import { snapshotShortcutLabel } from "../../../../product/shell/shortcutLabels";
import { useUi } from "../../../../product/state/ui";
import { usePopover } from "../../../../ui/usePopover";
import { useSnapshot } from "../../../snapshot";
import { openSkillsWorkflows, triggerPointAndChat } from "./composerQuickActions";

/** The composer + menu: attach, model, effort, permissions, Chief and reply scope, optional actions and stashes. */
export function ComposerPlusMenu({
  id,
  open,
  panelRef,
  trigger,
  onClose,
  onAttach,
  onPointAndChat = triggerPointAndChat,
  onCreateRoutine,
  onOpenSkills = openSkillsWorkflows,
  modelValue,
  modelTitle,
  modelDisabled,
  modelOpen,
  modelNote,
  onOpenModel,
  effortLabel,
  effortDisabled,
  onOpenEffort,
  access,
  onOpenAccess,
  stashCount,
  onOpenStash,
  onSearchHistory,
  children,
}: {
  id: string;
  open: boolean;
  panelRef: RefObject<HTMLDivElement | null>;
  trigger(): HTMLElement | null;
  onClose(): void;
  onAttach(): void;
  onPointAndChat?(): void;
  onCreateRoutine?(): void;
  onOpenSkills?(): void;
  modelValue: string;
  modelTitle: string;
  modelDisabled: boolean;
  modelOpen: boolean;
  modelNote?: ReactNode;
  onOpenModel(trigger: HTMLElement): void;
  effortLabel: string | null;
  effortDisabled: boolean;
  onOpenEffort(trigger: HTMLElement): void;
  access: { label: string; disabled: boolean; locked: string | null; dimmed: boolean } | null;
  onOpenAccess(trigger: HTMLElement): void;
  stashCount: number;
  onOpenStash(): void;
  onSearchHistory(): void;
  /** The action contributions, in their registered order. */
  children?: ReactNode;
}) {
  const popover = usePopover({ kind: "menu", root: panelRef, trigger, active: open, onClose });
  const snapshotShortcut = useUi((state) => state.snapshotShortcut);
  const snapshotStatus = useSnapshot((state) => state.status);
  const snapshotSupported = useSnapshot((state) => state.state?.supported ?? false);
  const snapshotPlatform = useSnapshot((state) => state.state?.platform);
  // An enabled composer already contributes its own capture action.
  const snapshotEnabled = useSnapshot((state) => state.state?.enabled);
  const showPointAndChat = snapshotStatus === "ready" && snapshotSupported && !snapshotEnabled;
  const pointAndChatBadge = snapshotShortcutLabel(snapshotShortcut, snapshotPlatform ? snapshotPlatform === "macos" : undefined);

  useEffect(() => {
    if (!open) return;
    panelRef.current?.querySelector<HTMLElement>('[role="menuitem"]:not(:disabled), [role="tab"][tabindex="0"]')?.focus();
  }, [open, panelRef]);

  // If focus was left inside the menu when it closed, hand it back to + rather than a hidden row.
  useEffect(() => {
    if (open) return;
    const active = document.activeElement;
    if (active instanceof HTMLElement && panelRef.current?.contains(active)) trigger()?.focus();
  }, [open, panelRef, trigger]);

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && event.key !== "Home" && event.key !== "End") return;
    const items = [...(panelRef.current?.querySelectorAll<HTMLElement>('[role="menuitem"]:not(:disabled), [role="tab"][tabindex="0"]') ?? [])];
    if (items.length === 0) return;
    event.preventDefault();
    const at = items.indexOf(document.activeElement as HTMLElement);
    const next = event.key === "Home" ? 0
      : event.key === "End" ? items.length - 1
      : (at + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
    items[at === -1 && event.key === "ArrowUp" ? items.length - 1 : next]?.focus();
  };

  // Every menu item closes the + menu after acting; sub-pickers anchor to the + trigger instead of overlapping the menu.
  const onClick = (event: MouseEvent<HTMLDivElement>) => {
    const item = event.target instanceof Element ? event.target.closest<HTMLElement>('[role="menuitem"]') : null;
    if (!item) return;
    popover.dismiss("select");
  };

  const openPicker = (openSub: (anchor: HTMLElement) => void) => (event: MouseEvent<HTMLButtonElement>) => {
    const anchor = trigger() ?? event.currentTarget;
    popover.dismiss("select");
    openSub(anchor);
  };

  return (
    <div
      ref={panelRef}
      id={id}
      className="composer-plus-menu"
      role="menu"
      aria-label="Composer actions"
      hidden={!open}
      onClick={onClick}
      onKeyDown={onKeyDown}
    >
      <div className="composer-plus-actions" data-composer-plus="4-items">
        <button
          type="button"
          role="menuitem"
          className="composer-plus-item"
          onClick={() => {
            popover.dismiss("select");
            onAttach();
          }}
        >
          <Paperclip size={17} aria-hidden />
          <span className="composer-plus-label">Attach files</span>
        </button>
        {showPointAndChat ? (
          <button
            type="button"
            role="menuitem"
            className="composer-plus-item"
            onClick={() => {
              popover.dismiss("select");
              onPointAndChat();
            }}
          >
            <Crosshair size={17} aria-hidden />
            <span className="composer-plus-label">Point and Chat</span>
            <kbd className="composer-plus-kbd">{pointAndChatBadge}</kbd>
          </button>
        ) : null}
        {onCreateRoutine ? (
          <button
            type="button"
            role="menuitem"
            className="composer-plus-item"
            onClick={() => {
              popover.dismiss("select");
              onCreateRoutine();
            }}
          >
            <Repeat size={17} aria-hidden />
            <span className="composer-plus-label">Create a routine</span>
          </button>
        ) : null}
        <button
          type="button"
          role="menuitem"
          className="composer-plus-item"
          onClick={() => {
            popover.dismiss("select");
            onOpenSkills();
          }}
        >
          <BookOpen size={17} aria-hidden />
          <span className="composer-plus-label">Skills &amp; workflows</span>
        </button>
      </div>
      <div className="composer-plus-sep" role="separator" />
      <button
        type="button"
        role="menuitem"
        className="composer-plus-item"
        data-model-trigger=""
        title={modelTitle}
        aria-haspopup="dialog"
        aria-expanded={modelOpen}
        disabled={modelDisabled}
        onClick={openPicker(onOpenModel)}
      >
        <Sparkles size={17} aria-hidden />
        <span className="composer-plus-label">Model</span>
        <span className="composer-plus-val" aria-hidden={modelTitle !== modelValue}>{modelValue}</span>
        {modelTitle !== modelValue && <span className="sr-only">{modelTitle}</span>}
        {modelNote}
        <span className="composer-plus-chev" aria-hidden>›</span>
      </button>
      {effortLabel ? (
        <button
          type="button"
          role="menuitem"
          className="composer-plus-item"
          data-effort-trigger=""
          aria-haspopup="menu"
          aria-label={`Effort: ${effortLabel}`}
          disabled={effortDisabled}
          onClick={openPicker(onOpenEffort)}
        >
          <SlidersHorizontal size={17} aria-hidden />
          <span className="composer-plus-label">Effort</span>
          <span className="composer-plus-val">{effortLabel}</span>
          <span className="composer-plus-chev" aria-hidden>›</span>
        </button>
      ) : null}
      {access ? (
        <button
          type="button"
          role="menuitem"
          className="composer-plus-item"
          aria-haspopup="menu"
          aria-label={`Permissions: ${access.label}`}
          title={access.locked ?? undefined}
          data-dimmed={access.dimmed || undefined}
          disabled={access.disabled}
          onClick={openPicker(onOpenAccess)}
        >
          <ShieldCheck size={17} aria-hidden />
          <span className="composer-plus-label">Permissions</span>
          <span className="composer-plus-val">{access.label}</span>
          <span className="composer-plus-chev" aria-hidden>›</span>
        </button>
      ) : null}
      <div className="composer-plus-sep" role="separator" />
      {children}
      {stashCount > 0 ? (
        <button type="button" role="menuitem" className="composer-plus-item" onClick={onOpenStash}>
          <Archive size={17} aria-hidden />
          <span className="composer-plus-label">Stashed prompts</span>
          <span className="composer-plus-val">{stashCount}</span>
        </button>
      ) : null}
      <button type="button" role="menuitem" className="composer-plus-item" aria-haspopup="dialog" onClick={onSearchHistory}>
        <Search size={17} aria-hidden />
        <span className="composer-plus-label">Search previous prompts</span>
      </button>
    </div>
  );
}
