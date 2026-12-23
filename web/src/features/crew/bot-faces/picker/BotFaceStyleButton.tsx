import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { BotFaceShape } from "../../../../generated/BotFaceShape";
import { BotFace } from "../BotFace";
import { BOT_FACE_STYLES } from "../styles/meta";
import type { BotFaceStyle, BotRole, BotSize } from "../types";
import { BotAvatarPicker, type BotAvatarChange } from "./BotAvatarPicker";
import { FaceStylePicker } from "./FaceStylePicker";
import "./faceStylePicker.css";

export interface BotFaceStyleButtonProps {
  role: BotRole;
  botName: string;
  value: BotFaceStyle;
  shape?: BotFaceShape;
  color?: string;
  sunglasses?: boolean;
  onChange: (style: BotFaceStyle) => void;
  onAvatarChange?: (next: BotAvatarChange) => void;
  onSunglassesChange?: (sunglasses: boolean) => void;
  size?: BotSize;
  animated?: boolean;
  disabled?: boolean;
  phaseSeed?: string;
  ariaLabel?: string;
  className?: string;
}

const POPOVER_GAP = 6;
const VIEWPORT_MARGIN = 12;
const FALLBACK_POPOVER_WIDTH = 368;
const FALLBACK_POPOVER_HEIGHT = 192;
const FALLBACK_AVATAR_POPOVER_WIDTH = 376;
const FALLBACK_AVATAR_POPOVER_HEIGHT = 360;

interface PopoverCoords {
  top: number;
  left: number;
}

/** Interactive BotFace trigger opening a portaled, keyboard-accessible 8-tile style picker popover. */
export function BotFaceStyleButton({
  role,
  botName,
  value,
  shape,
  color,
  sunglasses,
  onChange,
  onAvatarChange,
  onSunglassesChange,
  size = 40,
  animated = true,
  disabled = false,
  phaseSeed,
  ariaLabel,
  className,
}: BotFaceStyleButtonProps) {
  const [open, setOpen] = useState(false);
  const dialogId = useId();
  const isOpen = open && !disabled;
  const [coords, setCoords] = useState<PopoverCoords>({ top: VIEWPORT_MARGIN, left: VIEWPORT_MARGIN });
  const wrapRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);

  const currentMeta = BOT_FACE_STYLES.find((item) => item.id === value) ?? BOT_FACE_STYLES[0]!;
  const resolvedLabel = ariaLabel ?? `Change face style for ${botName}: ${currentMeta.label}`;

  const fallbackWidth = onAvatarChange ? FALLBACK_AVATAR_POPOVER_WIDTH : FALLBACK_POPOVER_WIDTH;
  const fallbackHeight = onAvatarChange ? FALLBACK_AVATAR_POPOVER_HEIGHT : FALLBACK_POPOVER_HEIGHT;

  const updatePosition = useCallback(() => {
    const triggerRect = triggerRef.current?.getBoundingClientRect();
    if (!triggerRect) return;

    const popoverRect = popoverRef.current?.getBoundingClientRect();
    const popoverWidth =
      popoverRect && popoverRect.width > 0
        ? popoverRect.width
        : Math.min(fallbackWidth, Math.max(0, window.innerWidth - VIEWPORT_MARGIN * 2));
    const popoverHeight =
      popoverRect && popoverRect.height > 0 ? popoverRect.height : fallbackHeight;

    const spaceBelow = window.innerHeight - triggerRect.bottom - POPOVER_GAP;
    const spaceAbove = triggerRect.top - POPOVER_GAP;
    const shouldFlip = spaceBelow < popoverHeight && spaceAbove >= spaceBelow;

    const top = shouldFlip
      ? Math.max(VIEWPORT_MARGIN, triggerRect.top - POPOVER_GAP - popoverHeight)
      : Math.min(
          Math.max(VIEWPORT_MARGIN, window.innerHeight - popoverHeight - VIEWPORT_MARGIN),
          triggerRect.bottom + POPOVER_GAP,
        );
    const maxLeft = Math.max(VIEWPORT_MARGIN, window.innerWidth - popoverWidth - VIEWPORT_MARGIN);
    const left = Math.min(maxLeft, Math.max(VIEWPORT_MARGIN, triggerRect.left));

    setCoords((prev) => (prev.top === top && prev.left === left ? prev : { top, left }));
  }, [fallbackHeight, fallbackWidth]);

  useLayoutEffect(() => {
    if (!isOpen) return;
    updatePosition();
  }, [isOpen, updatePosition]);

  useEffect(() => {
    if (disabled && open) setOpen(false);
  }, [disabled, open]);

  useEffect(() => {
    if (!isOpen) return;

    const checked = popoverRef.current?.querySelector<HTMLButtonElement>('[role="radio"][aria-checked="true"]');
    const first = popoverRef.current?.querySelector<HTMLButtonElement>('[role="radio"]');
    (checked ?? first)?.focus();

    const handlePointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (!target) return;
      if (!wrapRef.current?.contains(target) && !popoverRef.current?.contains(target)) {
        setOpen(false);
      }
    };

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        setOpen(false);
        triggerRef.current?.focus();
      }
    };

    document.addEventListener("pointerdown", handlePointerDown);
    document.addEventListener("keydown", handleKeyDown);
    window.addEventListener("resize", updatePosition);
    window.addEventListener("scroll", updatePosition, true);
    return () => {
      document.removeEventListener("pointerdown", handlePointerDown);
      document.removeEventListener("keydown", handleKeyDown);
      window.removeEventListener("resize", updatePosition);
      window.removeEventListener("scroll", updatePosition, true);
    };
  }, [isOpen, updatePosition]);

  const triggerSilhouette = value === "mochi" ? shape : undefined;
  const popover =
    isOpen && typeof document !== "undefined"
      ? createPortal(
          <div
            ref={popoverRef}
            id={dialogId}
            className={onAvatarChange ? "bf-style-popover bf-avatar-popover" : "bf-style-popover"}
            role="dialog"
            aria-label={`Face style for ${botName}`}
            style={{ top: `${coords.top}px`, left: `${coords.left}px` }}
          >
            {onAvatarChange ? (
              <BotAvatarPicker
                role={role}
                botName={botName}
                shape={shape}
                color={color}
                faceStyle={value}
                sunglasses={sunglasses}
                animated={animated}
                onChange={onAvatarChange}
                onStyleChange={onChange}
                onSunglassesChange={onSunglassesChange}
                onCommit={() => {
                  setOpen(false);
                  triggerRef.current?.focus();
                }}
              />
            ) : (
              <>
                <div className="bf-style-popover-head">
                  <span>Face style</span>
                  <span className="bf-style-popover-current">{currentMeta.label}</span>
                </div>
                <FaceStylePicker
                  compact
                  previewRole={role}
                  value={value}
                  animated={animated}
                  ariaLabel={`Choose face style for ${botName}`}
                  onChange={onChange}
                  onCommit={() => {
                    setOpen(false);
                    triggerRef.current?.focus();
                  }}
                />
              </>
            )}
          </div>,
          document.body,
        )
      : null;

  return (
    <div ref={wrapRef} className={className ? `bf-style-wrap ${className}` : "bf-style-wrap"}>
      <button
        ref={triggerRef}
        type="button"
        disabled={disabled}
        className="bf-style-btn"
        aria-haspopup="dialog"
        aria-expanded={isOpen}
        aria-controls={isOpen ? dialogId : undefined}
        aria-label={resolvedLabel}
        onClick={() => {
          if (!disabled) setOpen((prev) => !prev);
        }}
      >
        <BotFace
          role={role}
          faceStyle={value}
          shape={triggerSilhouette}
          color={color}
          sunglasses={sunglasses}
          size={size}
          halo
          animated={animated}
          phaseSeed={phaseSeed}
        />
        <span className="bf-style-btn-badge" aria-hidden="true">
          <svg width="8" height="8" viewBox="0 0 8 8" fill="none">
            <path d="M1.5 3L4 5.5L6.5 3" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </span>
      </button>

      {popover}
    </div>
  );
}
