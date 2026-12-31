import { Check, ChevronDown } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import type { EngineStatus } from "../../../api/types";
import { viewportBounds } from "../../../ui/usePopover";

interface MenuPosition {
  left: number;
  top: number;
  maxHeight: number;
  placement: "below" | "above";
}

const MENU_MARGIN = 8;
const MENU_GAP = 4;
const MENU_MIN_WIDTH = 210;
const MENU_MIN_HEIGHT = 80;

/** The engines the project allows, the project's default marked, and one chosen for the imported thread. */
export function EngineSelect({
  engines,
  value,
  defaultEngine,
  note,
  statusMessage,
  statusTone,
  placeholder = "Choose an engine",
  disabled,
  "aria-describedby": ariaDescribedBy,
  onChange,
}: {
  engines: readonly EngineStatus[];
  value: string;
  defaultEngine: string | null;
  note: string | null;
  statusMessage?: string | null;
  statusTone?: "loading" | "unavailable" | "empty";
  placeholder?: string;
  disabled: boolean;
  "aria-describedby"?: string;
  onChange(engine: string): void;
}) {
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<MenuPosition | null>(null);
  const wrap = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const optionRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const pendingFocusIndex = useRef<number | null>(null);
  const baseId = useId();
  const listboxId = `${baseId}-listbox`;
  const statusId = `${baseId}-status`;
  const noteId = `${baseId}-note`;
  const empty = engines.length === 0;
  const canOpen = !disabled && !empty;
  const menuOpen = open && canOpen;
  const chosen = engines.find((engine) => engine.id === value);
  const chosenLabel = chosen?.name ?? placeholder;
  const describedBy =
    [ariaDescribedBy, statusMessage ? statusId : undefined, note ? noteId : undefined].filter(Boolean).join(" ") || undefined;

  useEffect(() => {
    if (!canOpen && open) setOpen(false);
  }, [canOpen, open]);

  useEffect(() => {
    if (!menuOpen) return;
    const away = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (!wrap.current?.contains(target) && !menuRef.current?.contains(target)) setOpen(false);
    };
    document.addEventListener("pointerdown", away, true);
    return () => document.removeEventListener("pointerdown", away, true);
  }, [menuOpen]);

  useLayoutEffect(() => {
    if (!menuOpen) {
      setPos(null);
      return;
    }
    const updatePosition = () => {
      const trigger = button.current;
      const menu = menuRef.current;
      if (!trigger || !menu) return;
      const bounds = viewportBounds();
      const rect = trigger.getBoundingClientRect();
      const btnRight = rect.right / bounds.scale;
      const btnTop = rect.top / bounds.scale;
      const btnBottom = rect.bottom / bounds.scale;
      const spaceBelow = Math.max(0, bounds.height - btnBottom - MENU_GAP - MENU_MARGIN);
      const spaceAbove = Math.max(0, btnTop - MENU_GAP - MENU_MARGIN);
      const naturalHeight = Math.max(menu.scrollHeight, menu.offsetHeight, 120);
      const placeAbove = spaceBelow < naturalHeight && spaceAbove > spaceBelow;
      const maxHeight = Math.max(
        MENU_MIN_HEIGHT,
        Math.min(bounds.height - MENU_MARGIN * 2, placeAbove ? spaceAbove : spaceBelow),
      );
      const renderedHeight = Math.min(naturalHeight, maxHeight);
      const top = placeAbove
        ? Math.max(MENU_MARGIN, btnTop - MENU_GAP - renderedHeight)
        : Math.min(btnBottom + MENU_GAP, Math.max(MENU_MARGIN, bounds.height - MENU_MARGIN - renderedHeight));
      const menuWidth = Math.max(menu.offsetWidth, MENU_MIN_WIDTH);
      const maxLeft = Math.max(MENU_MARGIN, bounds.width - menuWidth - MENU_MARGIN);
      const left = Math.min(Math.max(MENU_MARGIN, btnRight - menuWidth), maxLeft);
      setPos({ left, top, maxHeight, placement: placeAbove ? "above" : "below" });
    };
    const dialog = wrap.current?.closest<HTMLDialogElement>("dialog[open]");
    for (const motion of dialog?.getAnimations?.() ?? []) {
      if (motion.playState === "running" && "transitionProperty" in motion && (motion.transitionProperty === "scale" || motion.transitionProperty === "translate")) {
        motion.finish();
      }
    }
    updatePosition();
    const onScroll = (event: Event) => {
      const target = event.target as Node | null;
      if (target && menuRef.current?.contains(target)) return;
      updatePosition();
    };
    window.addEventListener("resize", updatePosition);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("resize", updatePosition);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [menuOpen, engines.length]);

  useEffect(() => {
    if (!menuOpen || pendingFocusIndex.current === null) return;
    const idx = pendingFocusIndex.current;
    pendingFocusIndex.current = null;
    optionRefs.current[idx]?.focus();
  }, [menuOpen]);

  const close = () => {
    setOpen(false);
    button.current?.focus();
  };

  const focusOption = (index: number) => {
    if (engines.length === 0) return;
    const clamped = ((index % engines.length) + engines.length) % engines.length;
    optionRefs.current[clamped]?.focus();
  };

  const key = (event: KeyboardEvent<HTMLDivElement>) => {
    if (menuOpen && event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
      return;
    }
    if (menuOpen && event.key === "Tab") {
      setOpen(false);
      return;
    }
    if (!canOpen) return;
    const selectedIdx = engines.findIndex((engine) => engine.id === value);
    if (!menuOpen) {
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
      event.preventDefault();
      pendingFocusIndex.current = selectedIdx >= 0 ? selectedIdx : event.key === "ArrowUp" ? engines.length - 1 : 0;
      setOpen(true);
      return;
    }
    const activeIdx = optionRefs.current.findIndex((el) => el === document.activeElement);
    const next =
      event.key === "ArrowDown" ? (activeIdx >= 0 ? activeIdx + 1 : selectedIdx >= 0 ? selectedIdx : 0) :
      event.key === "ArrowUp" ? (activeIdx >= 0 ? activeIdx - 1 : selectedIdx >= 0 ? selectedIdx : engines.length - 1) :
      event.key === "Home" ? 0 :
      event.key === "End" ? engines.length - 1 : null;
    if (next === null) return;
    event.preventDefault();
    focusOption(next);
  };

  const portalHost = menuOpen ? wrap.current?.closest<HTMLDialogElement>("dialog[open]") ?? document.body : null;

  return (
    <div className="transcript-engine" onKeyDown={key}>
      <div className="transcript-engine-row">
        <span className="transcript-label">Engine</span>
        <div ref={wrap} className="transcript-engine-picker">
          <button
            ref={button}
            type="button"
            className="transcript-engine-button"
            role="combobox"
            aria-label={`Engine: ${chosenLabel}`}
            aria-haspopup="listbox"
            aria-expanded={menuOpen}
            aria-controls={menuOpen && portalHost ? listboxId : undefined}
            aria-disabled={!disabled && empty ? true : undefined}
            aria-describedby={describedBy}
            data-empty={empty ? "true" : undefined}
            disabled={disabled}
            onClick={() => {
              if (!canOpen) return;
              setOpen((current) => !current);
            }}
          >
            <span>{chosenLabel}</span>
            <ChevronDown size={14} aria-hidden />
          </button>
          {menuOpen && portalHost
            ? createPortal(
                <div
                  ref={menuRef}
                  id={listboxId}
                  className="transcript-engine-menu"
                  role="listbox"
                  aria-label="Engine"
                  data-placement={pos?.placement ?? "below"}
                  style={pos ? { left: pos.left, top: pos.top, maxHeight: pos.maxHeight } : undefined}
                >
                  {engines.map((engine, index) => (
                    <button
                      key={engine.id}
                      ref={(el) => {
                        optionRefs.current[index] = el;
                      }}
                      type="button"
                      role="option"
                      aria-selected={engine.id === value}
                      onClick={() => {
                        onChange(engine.id);
                        close();
                      }}
                    >
                      <span className="transcript-engine-check" aria-hidden>
                        {engine.id === value ? <Check size={14} /> : null}
                      </span>
                      <span className="transcript-engine-name">{engine.name}</span>
                      {engine.id === defaultEngine ? <span className="transcript-engine-default">Project default</span> : null}
                    </button>
                  ))}
                </div>,
                portalHost,
              )
            : null}
        </div>
      </div>
      {statusMessage ? (
        <p
          id={statusId}
          className="transcript-engine-note"
          data-engine-state={statusTone}
          role={statusTone === "loading" ? "status" : undefined}
        >
          {statusMessage}
        </p>
      ) : null}
      {note ? (
        <p id={noteId} className="transcript-engine-note">
          {note}
        </p>
      ) : null}
    </div>
  );
}
