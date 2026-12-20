import { Check, ChevronDown } from "lucide-react";
import {
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type JSX,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { usePopover } from "../usePopover";

export interface NativeSelectOption {
  value: string;
  label: string;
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
  className?: string;
  id?: string;
}

const EDGE_MARGIN = 8;
const POPOVER_GAP = 6;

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
  className,
  id,
}: NativeSelectProps): JSX.Element {
  const [open, setOpen] = useState(false);
  const [portalHost, setPortalHost] = useState<HTMLElement | null>(null);
  const [activeIndex, setActiveIndex] = useState(-1);
  const [coords, setCoords] = useState<{ top: number; left: number; minWidth: number }>({
    top: 0,
    left: 0,
    minWidth: 180,
  });

  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const optionRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const generatedId = useId();
  const listboxId = `${id ?? generatedId}-listbox`;

  const selectedOption = options.find((opt) => opt.value === value);

  const { dismiss } = usePopover({
    kind: "menu",
    root: popoverRef,
    trigger: () => triggerRef.current,
    active: open,
    onClose: () => {
      setOpen(false);
      setPortalHost(null);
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
    setPortalHost(dialog ?? document.body);
    setActiveIndex(startIdx);
    setOpen(true);
  };

  useLayoutEffect(() => {
    if (!open) return;
    const trigger = triggerRef.current;
    const popover = popoverRef.current;
    if (!trigger || !popover) return;

    const triggerRect = trigger.getBoundingClientRect();
    const minWidth = Math.max(180, Math.round(triggerRect.width));
    popover.style.minWidth = `${minWidth}px`;

    const popW = Math.max(popover.offsetWidth, minWidth);
    const popH = popover.offsetHeight;
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    const maxLeft = Math.max(EDGE_MARGIN, vw - popW - EDGE_MARGIN);
    const left = Math.min(Math.max(EDGE_MARGIN, triggerRect.left), maxLeft);

    const belowTop = triggerRect.bottom + POPOVER_GAP;
    const fitsBelow = belowTop + popH <= vh - EDGE_MARGIN;
    const aboveTop = triggerRect.top - POPOVER_GAP - popH;
    const top = fitsBelow
      ? belowTop
      : aboveTop >= EDGE_MARGIN
        ? aboveTop
        : Math.max(EDGE_MARGIN, vh - popH - EDGE_MARGIN);

    setCoords({ top, left, minWidth });
  }, [open, options.length]);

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
      setActiveIndex((prev) => findNextEnabled(options, prev + 1, 1));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setActiveIndex((prev) => findNextEnabled(options, prev - 1, -1));
    } else if (event.key === "Home") {
      event.preventDefault();
      setActiveIndex(findNextEnabled(options, 0, 1));
    } else if (event.key === "End") {
      event.preventDefault();
      setActiveIndex(findNextEnabled(options, options.length - 1, -1));
    } else if (event.key === "Enter" || event.key === " ") {
      const current = options[activeIndex];
      if (current && !current.disabled) {
        event.preventDefault();
        handleSelect(current);
      }
    }
  };

  const triggerClasses = className ? `native-select-trigger ${className}` : "native-select-trigger";

  return (
    <>
      <button
        ref={triggerRef}
        id={id}
        type="button"
        className={triggerClasses}
        disabled={disabled}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listboxId : undefined}
        aria-label={ariaLabel ?? ariaLabelProp}
        aria-describedby={ariaDescribedBy}
        aria-invalid={ariaInvalid}
        aria-labelledby={ariaLabelledBy}
        data-dialog-focus={dataDialogFocus ? "" : undefined}
        data-open={open ? "true" : "false"}
        onClick={() => (open ? dismiss("escape") : openMenu())}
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
              aria-label={ariaLabel ?? ariaLabelProp ?? placeholder}
              className="native-popover-surface native-select-popover"
              style={{ top: coords.top, left: coords.left, minWidth: coords.minWidth }}
              onKeyDown={handleListKeyDown}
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
                    onMouseEnter={() => {
                      if (!option.disabled) setActiveIndex(index);
                    }}
                    onClick={() => handleSelect(option)}
                  >
                    {option.icon ? (
                      <span className="native-select-option-icon" aria-hidden="true">
                        {option.icon}
                      </span>
                    ) : null}
                    <span className="native-select-option-copy">
                      <span className="native-select-option-label">{option.label}</span>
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
