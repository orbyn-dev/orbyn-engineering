import { Check, ChevronDown } from "lucide-react";
import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type JSX,
  type KeyboardEvent,
  type ReactNode,
  type Ref,
} from "react";
import { createPortal } from "react-dom";
import { usePopover, viewportBounds } from "../usePopover";

export interface NativeSelectOption {
  value: string;
  label: string;
  suffix?: string;
  description?: string;
  icon?: ReactNode;
  disabled?: boolean;
}

export interface NativeSelectProps {
  options: readonly NativeSelectOption[];
  value: string;
  onChange(value: string): void;
  placeholder?: string;
  ariaLabel?: string;
  "aria-label"?: string;
  "aria-describedby"?: string;
  "aria-invalid"?: boolean;
  "aria-labelledby"?: string;
  "data-dialog-focus"?: boolean;
  disabled?: boolean;
  title?: string;
  className?: string;
  id?: string;
  triggerRef?: Ref<HTMLButtonElement>;
}

const EDGE_MARGIN = 8;
const POPOVER_GAP = 6;
const DEFAULT_MAX_HEIGHT = 280;
const MIN_POPOVER_WIDTH = 180;
const MIN_POPOVER_HEIGHT = 80;
const POINTER_MOVE_THRESHOLD_PX = 2;

interface PointerPoint {
  x: number;
  y: number;
}

interface PointerLikeEvent {
  clientX: number;
  clientY: number;
  pointerType?: string;
}

interface PointerGuardState {
  guarded: boolean;
  origin: PointerPoint | null;
}

let mountedSelectCount = 0;
let lastKnownPointer: PointerPoint | null = null;

function shouldIgnorePointerEvent(event: PointerLikeEvent): boolean {
  return event.pointerType === "touch" || (event.clientX === 0 && event.clientY === 0);
}

function recordWindowPointer(event: MouseEvent | PointerEvent) {
  if (shouldIgnorePointerEvent(event)) return;
  lastKnownPointer = { x: event.clientX, y: event.clientY };
}

function armGuard(guard: PointerGuardState) {
  guard.guarded = true;
  guard.origin = lastKnownPointer;
}

function resetGuard(guard: PointerGuardState) {
  guard.guarded = false;
  guard.origin = null;
}

function unlockGuard(guard: PointerGuardState, x: number, y: number) {
  const point = { x, y };
  lastKnownPointer = point;
  guard.origin = point;
  guard.guarded = false;
}

function movedPastThreshold(origin: PointerPoint | null, x: number, y: number): boolean {
  return origin !== null && Math.hypot(x - origin.x, y - origin.y) >= POINTER_MOVE_THRESHOLD_PX;
}

/**
 * Tracks the latest pointer position while any NativeSelect is mounted so opening or
 * scrolling a listbox under a stationary cursor cannot steal keyboard focus.
 */
function retainPointerTracking(): () => void {
  if (typeof window === "undefined") return () => undefined;
  if (mountedSelectCount === 0) {
    window.addEventListener("pointermove", recordWindowPointer, { passive: true, capture: true });
    window.addEventListener("mousemove", recordWindowPointer, { passive: true, capture: true });
    window.addEventListener("pointerdown", recordWindowPointer, { passive: true, capture: true });
    window.addEventListener("mousedown", recordWindowPointer, { passive: true, capture: true });
  }
  mountedSelectCount += 1;
  let released = false;
  return () => {
    if (released) return;
    released = true;
    mountedSelectCount = Math.max(0, mountedSelectCount - 1);
    if (mountedSelectCount === 0) {
      window.removeEventListener("pointermove", recordWindowPointer, { capture: true });
      window.removeEventListener("mousemove", recordWindowPointer, { capture: true });
      window.removeEventListener("pointerdown", recordWindowPointer, { capture: true });
      window.removeEventListener("mousedown", recordWindowPointer, { capture: true });
      lastKnownPointer = null;
    }
  };
}

interface PopoverCoords {
  top: number;
  left: number;
  minWidth: number;
  maxWidth: number;
  maxHeight: number;
}

/**
 * Measures and clamps the fixed listbox in the pre-zoom CSS pixel space of `viewportBounds()`,
 * flipping above the trigger when more room exists there and bounding `maxWidth`/`maxHeight`
 * so long or wide lists stay inside the 8px viewport margin at every UI zoom level.
 */
function measureSelectPopover(trigger: HTMLElement, popover: HTMLElement): PopoverCoords {
  const bounds = viewportBounds();
  const triggerRect = trigger.getBoundingClientRect();
  const triggerLeft = triggerRect.left / bounds.scale;
  const triggerTop = triggerRect.top / bounds.scale;
  const triggerBottom = triggerRect.bottom / bounds.scale;
  const triggerWidth = triggerRect.width / bounds.scale;

  const maxWidth = Math.max(0, Math.floor(bounds.width - EDGE_MARGIN * 2));
  const availableHeight = Math.max(0, Math.floor(bounds.height - EDGE_MARGIN * 2));
  const minWidth = Math.min(maxWidth, Math.max(MIN_POPOVER_WIDTH, Math.round(triggerWidth)));

  // Constrain width in local CSS pixels before measuring so CSS `100vw` under root zoom cannot widen the list.
  const prevScrollTop = popover.scrollTop;
  popover.style.left = "0px";
  popover.style.minWidth = `${minWidth}px`;
  popover.style.maxWidth = `${maxWidth}px`;
  popover.style.maxHeight = "";

  const popW = Math.min(maxWidth, Math.max(popover.offsetWidth, minWidth));
  const maxLeft = Math.max(EDGE_MARGIN, bounds.width - popW - EDGE_MARGIN);
  const left = Math.min(Math.max(EDGE_MARGIN, triggerLeft), maxLeft);

  const spaceBelow = Math.min(
    availableHeight,
    Math.max(0, bounds.height - (triggerBottom + POPOVER_GAP) - EDGE_MARGIN),
  );
  const spaceAbove = Math.min(
    availableHeight,
    Math.max(0, triggerTop - POPOVER_GAP - EDGE_MARGIN),
  );
  const naturalHeight = Math.min(
    DEFAULT_MAX_HEIGHT,
    Math.max(popover.offsetHeight, popover.scrollHeight),
  );
  const placeAbove = naturalHeight > spaceBelow && spaceAbove > spaceBelow;
  const sideSpace = Math.floor(placeAbove ? spaceAbove : spaceBelow);
  const maxHeight = Math.min(
    DEFAULT_MAX_HEIGHT,
    availableHeight,
    Math.max(sideSpace, MIN_POPOVER_HEIGHT),
  );
  const renderedHeight = Math.min(naturalHeight, maxHeight);
  const maxTop = Math.max(EDGE_MARGIN, bounds.height - EDGE_MARGIN - renderedHeight);
  const rawTop = placeAbove
    ? triggerTop - POPOVER_GAP - renderedHeight
    : triggerBottom + POPOVER_GAP;
  const top = Math.min(Math.max(EDGE_MARGIN, rawTop), maxTop);

  popover.style.left = `${left}px`;
  popover.style.top = `${top}px`;
  popover.style.maxHeight = `${maxHeight}px`;
  popover.scrollTop = prevScrollTop;

  return { top, left, minWidth, maxWidth, maxHeight };
}

function findNextEnabled(
  options: readonly NativeSelectOption[],
  start: number,
  step: 1 | -1,
): number {
  const len = options.length;
  if (len === 0) return -1;
  for (let i = 0; i < len; i += 1) {
    const idx = (start + step * i + len) % len;
    if (!options[idx]?.disabled) return idx;
  }
  return -1;
}

function readLabelTextWithoutTrigger(node: Node, trigger: HTMLElement): string {
  if (node === trigger) return "";
  if (node.nodeType === Node.TEXT_NODE) return node.textContent ?? "";
  if (node.nodeType !== Node.ELEMENT_NODE) return "";
  const el = node as Element;
  if (el.getAttribute("aria-hidden") === "true" || el.hasAttribute("hidden")) return "";
  if (el.tagName === "STYLE" || el.tagName === "SCRIPT") return "";
  const ariaLabel = el.getAttribute("aria-label")?.trim();
  if (ariaLabel) return ariaLabel;
  if (el.tagName === "IMG") return el.getAttribute("alt") ?? "";
  let text = "";
  for (const child of el.childNodes) {
    text += readLabelTextWithoutTrigger(child, trigger);
  }
  return text;
}

function readAssociatedLabelText(trigger: HTMLButtonElement | null): string | undefined {
  if (!trigger?.labels || trigger.labels.length === 0) return undefined;
  const parts: string[] = [];
  for (const label of trigger.labels) {
    const text = readLabelTextWithoutTrigger(label, trigger).replace(/\s+/g, " ").trim();
    if (text) parts.push(text);
  }
  const combined = parts.join(" ").trim();
  return combined.length > 0 ? combined : undefined;
}

export function NativeSelect({
  options,
  value,
  onChange,
  placeholder = "Select…",
  ariaLabel,
  "aria-label": ariaLabelProp,
  "aria-describedby": ariaDescribedBy,
  "aria-invalid": ariaInvalid,
  "aria-labelledby": ariaLabelledBy,
  "data-dialog-focus": dataDialogFocus,
  disabled = false,
  title,
  className,
  id,
  triggerRef: externalTriggerRef,
}: NativeSelectProps): JSX.Element {
  const [open, setOpen] = useState(false);
  const [portalHost, setPortalHost] = useState<HTMLElement | null>(null);
  const [activeIndex, setActiveIndex] = useState(-1);
  const [coords, setCoords] = useState<PopoverCoords | null>(null);
  const [associatedLabel, setAssociatedLabel] = useState<string | undefined>(undefined);

  const explicitLabelledBy = ariaLabelledBy?.trim() ? ariaLabelledBy : undefined;
  const rawAriaLabel = ariaLabel ?? ariaLabelProp;
  const explicitAriaLabel = rawAriaLabel?.trim() ? rawAriaLabel : undefined;

  const triggerRef = useRef<HTMLButtonElement>(null);
  const setTriggerRef = useCallback(
    (node: HTMLButtonElement | null) => {
      triggerRef.current = node;
      if (typeof externalTriggerRef === "function") externalTriggerRef(node);
      else if (externalTriggerRef) externalTriggerRef.current = node;
    },
    [externalTriggerRef],
  );
  const popoverRef = useRef<HTMLDivElement>(null);
  const optionRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const pointerGuardRef = useRef<PointerGuardState>({ guarded: false, origin: null });
  const generatedId = useId();
  const listboxId = `${id ?? generatedId}-listbox`;

  useEffect(() => retainPointerTracking(), []);

  const selectedOption = options.find((opt) => opt.value === value);

  const { dismiss } = usePopover({
    kind: "menu",
    root: popoverRef,
    trigger: () => triggerRef.current,
    active: open,
    onClose: () => {
      resetGuard(pointerGuardRef.current);
      setOpen(false);
      setPortalHost(null);
      setAssociatedLabel(undefined);
    },
  });

  const openMenu = (preferredIndex?: number) => {
    if (disabled) return;
    const selectedIdx = options.findIndex((opt) => opt.value === value && !opt.disabled);
    const startIdx =
      preferredIndex !== undefined
        ? preferredIndex
        : selectedIdx >= 0
          ? selectedIdx
          : findNextEnabled(options, 0, 1);
    const dialog = triggerRef.current?.closest<HTMLDialogElement>("dialog[open]");
    // A keyboard open can beat the dialog entrance. Settle its positioning before anchoring the menu.
    for (const motion of dialog?.getAnimations?.() ?? []) {
      if (motion.playState === "running" && "transitionProperty" in motion &&
        (motion.transitionProperty === "scale" || motion.transitionProperty === "translate")) {
        motion.finish();
      }
    }
    setAssociatedLabel(
      explicitLabelledBy || explicitAriaLabel
        ? undefined
        : readAssociatedLabelText(triggerRef.current),
    );
    armGuard(pointerGuardRef.current);
    setPortalHost(dialog ?? document.body);
    setActiveIndex(startIdx);
    setOpen(true);
  };

  useLayoutEffect(() => {
    if (!open || explicitLabelledBy || explicitAriaLabel) {
      setAssociatedLabel(undefined);
      return;
    }
    setAssociatedLabel(readAssociatedLabelText(triggerRef.current));
  }, [open, id, explicitLabelledBy, explicitAriaLabel]);

  const optionsKey = options
    .map((opt) => `${opt.value}\0${opt.label}\0${opt.suffix ?? ""}\0${opt.description ?? ""}\0${opt.disabled ? "1" : "0"}`)
    .join("\u0001");

  useLayoutEffect(() => {
    if (!open) {
      setCoords(null);
      return;
    }
    const trigger = triggerRef.current;
    const popover = popoverRef.current;
    if (!trigger || !popover) return;
    armGuard(pointerGuardRef.current);
    const next = measureSelectPopover(trigger, popover);
    setCoords((prev) =>
      prev &&
      prev.top === next.top &&
      prev.left === next.left &&
      prev.minWidth === next.minWidth &&
      prev.maxWidth === next.maxWidth &&
      prev.maxHeight === next.maxHeight
        ? prev
        : next,
    );
  }, [open, optionsKey]);

  useLayoutEffect(() => {
    if (!open || activeIndex < 0) return;
    optionRefs.current[activeIndex]?.focus();
  }, [open, activeIndex]);

  const handleSelect = (option: NativeSelectOption) => {
    if (option.disabled) return;
    onChange(option.value);
    dismiss("select");
  };

  const handleTriggerKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (disabled) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!open) {
        const start =
          event.key === "ArrowDown"
            ? findNextEnabled(options, 0, 1)
            : findNextEnabled(options, options.length - 1, -1);
        openMenu(start);
      }
    }
  };

  const handleListKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      armGuard(pointerGuardRef.current);
      setActiveIndex((prev) => findNextEnabled(options, prev + 1, 1));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      armGuard(pointerGuardRef.current);
      setActiveIndex((prev) =>
        findNextEnabled(options, prev >= 0 ? prev - 1 : options.length - 1, -1),
      );
    } else if (event.key === "Home") {
      event.preventDefault();
      armGuard(pointerGuardRef.current);
      setActiveIndex(findNextEnabled(options, 0, 1));
    } else if (event.key === "End") {
      event.preventDefault();
      armGuard(pointerGuardRef.current);
      setActiveIndex(findNextEnabled(options, options.length - 1, -1));
    } else if (event.key === "Enter" || event.key === " ") {
      const current = options[activeIndex];
      if (current && !current.disabled) {
        event.preventDefault();
        handleSelect(current);
      }
    }
  };

  const handleListboxPointerMove = (event: PointerLikeEvent) => {
    if (shouldIgnorePointerEvent(event)) return;
    const guard = pointerGuardRef.current;
    if (!guard.guarded) return;
    if (guard.origin === null) {
      const point = { x: event.clientX, y: event.clientY };
      guard.origin = point;
      lastKnownPointer = point;
      return;
    }
    if (movedPastThreshold(guard.origin, event.clientX, event.clientY)) {
      unlockGuard(guard, event.clientX, event.clientY);
    }
  };

  const handleOptionPointer = (
    index: number,
    option: NativeSelectOption,
    event: PointerLikeEvent,
  ) => {
    if (shouldIgnorePointerEvent(event)) return;
    const guard = pointerGuardRef.current;
    if (guard.guarded) {
      if (guard.origin === null) {
        const point = { x: event.clientX, y: event.clientY };
        guard.origin = point;
        lastKnownPointer ??= point;
        return;
      }
      if (!movedPastThreshold(guard.origin, event.clientX, event.clientY)) return;
      unlockGuard(guard, event.clientX, event.clientY);
    } else {
      lastKnownPointer = { x: event.clientX, y: event.clientY };
    }
    if (!option.disabled) {
      setActiveIndex((prev) => (prev === index ? prev : index));
    }
  };

  const triggerClasses = className ? `native-select-trigger ${className}` : "native-select-trigger";
  const listboxLabelledBy = explicitLabelledBy;
  const listboxAriaLabel = listboxLabelledBy
    ? undefined
    : explicitAriaLabel ?? associatedLabel ?? placeholder;

  return (
    <>
      <button
        ref={setTriggerRef}
        id={id}
        type="button"
        className={triggerClasses}
        disabled={disabled}
        title={title}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listboxId : undefined}
        aria-label={rawAriaLabel}
        aria-describedby={ariaDescribedBy}
        aria-invalid={ariaInvalid}
        aria-labelledby={ariaLabelledBy}
        data-dialog-focus={dataDialogFocus ? "" : undefined}
        data-open={open ? "true" : "false"}
        onPointerDown={(event) => {
          if (!shouldIgnorePointerEvent(event)) {
            lastKnownPointer = { x: event.clientX, y: event.clientY };
          }
        }}
        onClick={(event) => {
          if (event.detail > 0 && !shouldIgnorePointerEvent(event)) {
            lastKnownPointer = { x: event.clientX, y: event.clientY };
          }
          if (open) dismiss("escape");
          else openMenu();
        }}
        onKeyDown={handleTriggerKeyDown}
      >
        {selectedOption?.icon ? (
          <span className="native-select-icon" aria-hidden="true">
            {selectedOption.icon}
          </span>
        ) : null}
        <span
          className={
            selectedOption ? "native-select-value" : "native-select-value native-select-placeholder"
          }
        >
          {selectedOption ? selectedOption.label : placeholder}
        </span>
        {selectedOption?.suffix ? (
          <span className="native-select-suffix">{selectedOption.suffix}</span>
        ) : null}
        <ChevronDown
          size={14}
          strokeWidth={1.5}
          className="native-select-chevron"
          data-open={open ? "true" : "false"}
          aria-hidden="true"
        />
      </button>
      {open
        ? createPortal(
            <div
              ref={popoverRef}
              id={listboxId}
              role="listbox"
              aria-label={listboxAriaLabel}
              aria-labelledby={listboxLabelledBy}
              className="native-popover-surface native-select-popover"
              style={
                coords
                  ? {
                      top: coords.top,
                      left: coords.left,
                      minWidth: coords.minWidth,
                      maxWidth: coords.maxWidth,
                      maxHeight: coords.maxHeight,
                    }
                  : { top: 0, left: 0, minWidth: MIN_POPOVER_WIDTH }
              }
              onKeyDown={handleListKeyDown}
              onScroll={() => armGuard(pointerGuardRef.current)}
              onPointerMove={handleListboxPointerMove}
              onMouseMove={handleListboxPointerMove}
            >
              {options.map((option, index) => {
                const isSelected = option.value === value;
                return (
                  <button
                    key={option.value}
                    ref={(el) => {
                      optionRefs.current[index] = el;
                    }}
                    type="button"
                    role="option"
                    aria-selected={isSelected}
                    disabled={option.disabled}
                    className="native-select-option"
                    data-selected={isSelected ? "true" : "false"}
                    tabIndex={index === activeIndex ? 0 : -1}
                    onPointerEnter={(event) => handleOptionPointer(index, option, event)}
                    onMouseEnter={(event) => handleOptionPointer(index, option, event)}
                    onPointerMove={(event) => handleOptionPointer(index, option, event)}
                    onMouseMove={(event) => handleOptionPointer(index, option, event)}
                    onClick={() => handleSelect(option)}
                  >
                    {option.icon ? (
                      <span className="native-select-option-icon" aria-hidden="true">
                        {option.icon}
                      </span>
                    ) : null}
                    <span className="native-select-option-copy">
                      <span className="native-select-option-label">
                        {option.label}
                        {option.suffix ?? ""}
                      </span>
                      {option.description ? (
                        <span className="native-select-option-desc">{option.description}</span>
                      ) : null}
                    </span>
                    <span className="native-select-option-check" aria-hidden="true">
                      {isSelected ? <Check size={14} strokeWidth={1.75} /> : null}
                    </span>
                  </button>
                );
              })}
            </div>,
            portalHost?.isConnected ? portalHost : document.body,
          )
        : null}
    </>
  );
}
