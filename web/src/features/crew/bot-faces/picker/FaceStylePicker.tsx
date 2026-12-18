import { useRef, type KeyboardEvent } from "react";
import { BotFace } from "../BotFace";
import { BOT_FACE_STYLES } from "../styles/meta";
import type { BotFaceStyle, BotRole } from "../types";
import "./faceStylePicker.css";

export interface FaceStylePickerProps {
  value: BotFaceStyle;
  onChange: (style: BotFaceStyle) => void;
  onCommit?: (style: BotFaceStyle) => void;
  previewRole?: BotRole;
  animated?: boolean;
  compact?: boolean;
  ariaLabel?: string;
  className?: string;
}

const COLUMNS = 4;

/** 8-tile visual Baby-Founder style selector with WAI-ARIA radiogroup keyboard navigation. */
export function FaceStylePicker({
  value,
  onChange,
  onCommit,
  previewRole = "chief_of_staff",
  animated = true,
  compact = false,
  ariaLabel = "Bot face style",
  className,
}: FaceStylePickerProps) {
  const tileRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const activeIndex = BOT_FACE_STYLES.findIndex((item) => item.id === value);
  const focusableIndex = activeIndex >= 0 ? activeIndex : 0;

  const moveFocus = (nextIndex: number) => {
    const count = BOT_FACE_STYLES.length;
    const wrapped = ((nextIndex % count) + count) % count;
    const item = BOT_FACE_STYLES[wrapped];
    if (!item) return;
    tileRefs.current[wrapped]?.focus();
    onChange(item.id);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    switch (event.key) {
      case "ArrowRight":
        event.preventDefault();
        moveFocus(index + 1);
        break;
      case "ArrowLeft":
        event.preventDefault();
        moveFocus(index - 1);
        break;
      case "ArrowDown":
        event.preventDefault();
        moveFocus(index + COLUMNS);
        break;
      case "ArrowUp":
        event.preventDefault();
        moveFocus(index - COLUMNS);
        break;
      case "Home":
        event.preventDefault();
        moveFocus(0);
        break;
      case "End":
        event.preventDefault();
        moveFocus(BOT_FACE_STYLES.length - 1);
        break;
      case "Enter":
      case " ": {
        event.preventDefault();
        const item = BOT_FACE_STYLES[index];
        if (!item) break;
        onChange(item.id);
        onCommit?.(item.id);
        break;
      }
    }
  };

  return (
    <div
      className={className ? `bf-picker ${className}` : "bf-picker"}
      role="radiogroup"
      aria-label={ariaLabel}
      data-compact={compact ? "true" : "false"}
    >
      {BOT_FACE_STYLES.map((item, index) => {
        const selected = item.id === value;
        return (
          <button
            key={item.id}
            ref={(el) => {
              tileRefs.current[index] = el;
            }}
            type="button"
            role="radio"
            aria-checked={selected}
            tabIndex={index === focusableIndex ? 0 : -1}
            className="bf-picker-tile"
            title={item.description}
            data-style-option={item.id}
            onClick={() => {
              onChange(item.id);
              onCommit?.(item.id);
            }}
            onKeyDown={(event) => handleKeyDown(event, index)}
          >
            <BotFace
              role={previewRole}
              faceStyle={item.id}
              size={compact ? 32 : 40}
              halo={false}
              animated={animated}
            />
            <span className="bf-picker-label">{item.label}</span>
          </button>
        );
      })}
    </div>
  );
}
