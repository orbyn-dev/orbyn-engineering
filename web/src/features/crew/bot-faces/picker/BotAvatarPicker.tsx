import { useRef, useState, type KeyboardEvent } from "react";
import type { BotFaceShape } from "../../../../generated/BotFaceShape";
import { BotFace } from "../BotFace";
import { BOT_COLOR_PALETTE, resolveBotColor, type BotColorId } from "../styles/palette";
import { BOT_SILHOUETTES, normalizeBotSilhouette, silhouetteMetaOf, type BotSilhouetteId } from "../styles/silhouettes";
import { DEFAULT_BOT_FACE_STYLE } from "../styles/meta";
import type { BotFaceStyle, BotRole } from "../types";
import { FaceStylePicker } from "./FaceStylePicker";
import "./faceStylePicker.css";

export interface BotAvatarChange {
  face_shape: BotFaceShape;
  face_color: string;
  faceStyle?: BotFaceStyle;
}

export interface BotAvatarPickerProps {
  role: BotRole;
  botName?: string;
  shape?: BotFaceShape;
  color?: string;
  faceStyle?: BotFaceStyle;
  sunglasses?: boolean;
  animated?: boolean;
  showStylePicker?: boolean;
  onChange: (next: BotAvatarChange) => void;
  onStyleChange?: (style: BotFaceStyle) => void;
  onSunglassesChange?: (sunglasses: boolean) => void;
  onCommit?: () => void;
  className?: string;
}

function handleRadioGridKey<T>(
  event: KeyboardEvent<HTMLButtonElement>,
  index: number,
  items: readonly T[],
  stepY: number,
  refs: Array<HTMLButtonElement | null>,
  onSelect: (item: T) => void,
  onCommit?: () => void,
) {
  const count = items.length;
  const move = (target: number) => {
    const wrapped = ((target % count) + count) % count;
    const item = items[wrapped];
    if (!item) return;
    refs[wrapped]?.focus();
    onSelect(item);
  };
  if (event.key === "ArrowRight") { event.preventDefault(); move(index + 1); }
  else if (event.key === "ArrowLeft") { event.preventDefault(); move(index - 1); }
  else if (event.key === "ArrowDown") { event.preventDefault(); move(index + stepY); }
  else if (event.key === "ArrowUp") { event.preventDefault(); move(index - stepY); }
  else if (event.key === "Home") { event.preventDefault(); move(0); }
  else if (event.key === "End") { event.preventDefault(); move(count - 1); }
  else if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    if (items[index]) onSelect(items[index]!);
    onCommit?.();
  }
}

/** Tactile 14-silhouette × 10-AA-color Bot Avatar Picker with live preview, sunglasses toggle, and legacy styles. */
export function BotAvatarPicker({
  role,
  botName = "Bot",
  shape,
  color,
  faceStyle = DEFAULT_BOT_FACE_STYLE,
  sunglasses: controlledSunglasses,
  animated = true,
  showStylePicker = true,
  onChange,
  onStyleChange,
  onSunglassesChange,
  onCommit,
  className,
}: BotAvatarPickerProps) {
  const [localSunglasses, setLocalSunglasses] = useState(false);
  const sunglasses = controlledSunglasses ?? localSunglasses;
  const shapeRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const colorRefs = useRef<Array<HTMLButtonElement | null>>([]);

  const activeShape: BotSilhouetteId = normalizeBotSilhouette(shape, role);
  const resolvedColor = resolveBotColor(color, role);
  const activeColorId: BotColorId | null = resolvedColor.id;
  const activeColorWire = activeColorId ?? resolvedColor.bg;
  const activeShapeMeta = silhouetteMetaOf(activeShape, role);
  const activeSwatch = BOT_COLOR_PALETTE.find((s) => s.id === activeColorId);
  const shapeIndex = Math.max(0, BOT_SILHOUETTES.findIndex((s) => s.id === activeShape));
  const colorIndex = Math.max(0, BOT_COLOR_PALETTE.findIndex((s) => s.id === activeColorId));
  const usingOrganic = faceStyle === "mochi";

  const selectShape = (nextShape: BotSilhouetteId) =>
    onChange({ face_shape: nextShape, face_color: activeColorWire, faceStyle: "mochi" });
  const selectColor = (nextColor: BotColorId) =>
    onChange({ face_shape: activeShape, face_color: nextColor, faceStyle: "mochi" });

  const toggleSunglasses = () => {
    const next = !sunglasses;
    if (controlledSunglasses === undefined) setLocalSunglasses(next);
    onSunglassesChange?.(next);
  };

  return (
    <div className={className ? `bf-avatar-picker ${className}` : "bf-avatar-picker"} data-avatar-picker="true">
      <div className="bf-avatar-preview-bar">
        <div className="bf-avatar-preview-stage">
          <BotFace
            role={role}
            shape={usingOrganic ? activeShape : undefined}
            color={activeColorWire}
            faceStyle={faceStyle}
            sunglasses={sunglasses}
            state="idle"
            size={40}
            halo
            animated={animated}
            phaseSeed={`preview:${botName}`}
            label={`${botName} avatar preview`}
          />
        </div>
        <div className="bf-avatar-preview-meta">
          <span className="bf-avatar-preview-name">{botName}</span>
          <span className="bf-avatar-preview-sub">
            {activeShapeMeta.label} · {resolvedColor.label}
            {activeSwatch ? ` · ${activeSwatch.contrastLabel} AA` : ""}
          </span>
        </div>
        <button
          type="button"
          className="bf-shades-toggle"
          aria-pressed={sunglasses}
          aria-label={`Toggle Wayfarer sunglasses for ${botName}`}
          title="Optional Wayfarer sunglasses"
          onClick={toggleSunglasses}
        >
          <svg width="15" height="10" viewBox="0 0 18 11" fill="none" aria-hidden="true">
            <path d="M1 3.5H17" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
            <rect x="1.5" y="2.5" width="6.2" height="5.5" rx="1.8" fill="currentColor" />
            <rect x="10.3" y="2.5" width="6.2" height="5.5" rx="1.8" fill="currentColor" />
          </svg>
          <span>Shades</span>
        </button>
      </div>

      <div className="bf-avatar-section">
        <div className="bf-avatar-section-head">
          <span>Silhouette</span>
          <span className="bf-avatar-section-val">{activeShapeMeta.label}</span>
        </div>
        <div className="bf-shape-grid" role="radiogroup" aria-label={`Avatar silhouette for ${botName}`}>
          {BOT_SILHOUETTES.map((item, index) => (
            <button
              key={item.id}
              ref={(el) => { shapeRefs.current[index] = el; }}
              type="button"
              role="radio"
              aria-checked={usingOrganic && item.id === activeShape}
              aria-label={item.label}
              title={item.label}
              tabIndex={index === shapeIndex ? 0 : -1}
              className="bf-shape-tile"
              data-silhouette-option={item.id}
              onClick={() => selectShape(item.id)}
              onKeyDown={(e) => handleRadioGridKey(e, index, BOT_SILHOUETTES, 7, shapeRefs.current, (s) => selectShape(s.id), onCommit)}
            >
              <svg width="24" height="24" viewBox="4 4 56 56" aria-hidden="true">
                <path d={item.path} fill={resolvedColor.bg} />
                <rect x="22" y="26" width="5.5" height="10.5" rx="2.75" fill={resolvedColor.ink} />
                <rect x="36.5" y="26" width="5.5" height="10.5" rx="2.75" fill={resolvedColor.ink} />
              </svg>
            </button>
          ))}
        </div>
      </div>

      <div className="bf-avatar-section">
        <div className="bf-avatar-section-head">
          <span>Color</span>
          <span className="bf-avatar-section-val">{resolvedColor.label}</span>
        </div>
        <div className="bf-swatch-row" role="radiogroup" aria-label={`Avatar color for ${botName}`}>
          {BOT_COLOR_PALETTE.map((swatch, index) => (
            <button
              key={swatch.id}
              ref={(el) => { colorRefs.current[index] = el; }}
              type="button"
              role="radio"
              aria-checked={swatch.id === activeColorId}
              aria-label={swatch.label}
              title={`${swatch.label} (${swatch.bg} · ${swatch.contrastLabel} AA)`}
              tabIndex={index === colorIndex ? 0 : -1}
              className="bf-swatch-dot"
              data-color-option={swatch.id}
              style={{ backgroundColor: swatch.bg }}
              onClick={() => selectColor(swatch.id)}
              onKeyDown={(e) => handleRadioGridKey(e, index, BOT_COLOR_PALETTE, 1, colorRefs.current, (s) => selectColor(s.id), onCommit)}
            >
              <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
                <circle cx="4" cy="6" r="1.4" fill={swatch.ink} />
                <circle cx="8" cy="6" r="1.4" fill={swatch.ink} />
              </svg>
            </button>
          ))}
        </div>
      </div>

      {showStylePicker && onStyleChange ? (
        <div className="bf-avatar-section bf-avatar-styles-section">
          <div className="bf-avatar-section-head"><span>Character style</span></div>
          <FaceStylePicker
            compact
            previewRole={role}
            value={faceStyle}
            animated={false}
            ariaLabel={`Choose face style for ${botName}`}
            onChange={onStyleChange}
            onCommit={onCommit}
          />
        </div>
      ) : null}
    </div>
  );
}
