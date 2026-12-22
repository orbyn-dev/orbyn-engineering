export interface OverlayPoint {
  x: number;
  y: number;
}

export interface OverlayRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface OverlayLandmarkItem {
  id: number;
  rect: OverlayRect;
  label?: string | null;
}

export type OverlayMode = "guide_only" | "controlled";

export type DesktopOverlayCommand =
  | { kind: "mark"; rect: OverlayRect; label?: string | null; mode?: OverlayMode | null }
  | { kind: "circle"; x: number; y: number; radius: number; label?: string | null; mode?: OverlayMode | null }
  | { kind: "arrow"; from: OverlayPoint; to: OverlayPoint; label?: string | null; mode?: OverlayMode | null }
  | { kind: "landmarks"; items: readonly OverlayLandmarkItem[]; mode?: OverlayMode | null }
  | { kind: "answer_card"; x: number; y: number; title?: string | null; body: string; mode?: OverlayMode | null }
  | { kind: "pre_click_ripple"; x: number; y: number; mode?: OverlayMode | null }
  | { kind: "clear"; mode?: OverlayMode | null };

export interface OverlayCommandEvent {
  mode?: OverlayMode | null;
  command: DesktopOverlayCommand;
}

export interface OverlayStateSnapshot {
  mode?: OverlayMode | null;
  commands: readonly DesktopOverlayCommand[];
}

export interface OverlayMark {
  id: number;
  rect: OverlayRect;
  label: string | null;
}

export interface OverlayArrow {
  id: number;
  from: OverlayPoint;
  to: OverlayPoint;
  label: string | null;
}

export interface OverlayRipple {
  id: number;
  x: number;
  y: number;
  createdAt: number;
}

export interface OverlayCircle {
  id: number;
  x: number;
  y: number;
  radius: number;
  label: string | null;
}

export interface OverlayAnswerCard {
  id: number;
  x: number;
  y: number;
  title: string | null;
  body: string;
}

export interface OverlayState {
  marks: readonly OverlayMark[];
  circles: readonly OverlayCircle[];
  arrows: readonly OverlayArrow[];
  landmarks: readonly OverlayLandmarkItem[];
  answerCards: readonly OverlayAnswerCard[];
  ripples: readonly OverlayRipple[];
  mode: OverlayMode | null;
  nextId: number;
}

export interface ViewportSize {
  width: number;
  height: number;
}

export interface LabelPlacement {
  x: number;
  y: number;
  placement: "above" | "below" | "inside";
}

export const OVERLAY_COMMAND_EVENT = "computer:overlay_command";
export const OVERLAY_MODE_EVENT = "computer:overlay_mode";
export const PRE_CLICK_RIPPLE_DURATION_MS = 350;

const EDGE_MARGIN = 8;
const LABEL_GAP = 6;
const ESTIMATED_PILL_HEIGHT = 24;
const ESTIMATED_CHAR_WIDTH = 6.8;
const ESTIMATED_PILL_PADDING_X = 20;
const MAX_PILL_WIDTH = 280;
const BADGE_SIZE = 20;

export function createEmptyOverlayState(mode: OverlayMode | null = null): OverlayState {
  return {
    marks: [],
    circles: [],
    arrows: [],
    landmarks: [],
    answerCards: [],
    ripples: [],
    mode,
    nextId: 1,
  };
}

function normalizeLabel(label: string | null | undefined): string | null {
  if (typeof label !== "string") return null;
  const trimmed = label.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function normalizeRect(rect: OverlayRect): OverlayRect {
  const x = rect.width < 0 ? rect.x + rect.width : rect.x;
  const y = rect.height < 0 ? rect.y + rect.height : rect.y;
  return {
    x,
    y,
    width: Math.abs(rect.width),
    height: Math.abs(rect.height),
  };
}

function resolveMode(current: OverlayMode | null, incoming?: OverlayMode | null): OverlayMode | null {
  if (incoming === undefined) return current;
  return incoming;
}

export function applyOverlayCommand(
  state: OverlayState,
  cmd: DesktopOverlayCommand,
  nowMs: number = Date.now(),
): OverlayState {
  const mode = resolveMode(state.mode, cmd.mode);

  switch (cmd.kind) {
    case "mark": {
      const mark: OverlayMark = {
        id: state.nextId,
        rect: normalizeRect(cmd.rect),
        label: normalizeLabel(cmd.label),
      };
      return {
        ...state,
        mode,
        marks: [...state.marks, mark],
        nextId: state.nextId + 1,
      };
    }
    case "circle": {
      const circle: OverlayCircle = {
        id: state.nextId,
        x: cmd.x,
        y: cmd.y,
        radius: Math.max(4, Math.abs(cmd.radius)),
        label: normalizeLabel(cmd.label),
      };
      return {
        ...state,
        mode,
        circles: [...state.circles, circle],
        nextId: state.nextId + 1,
      };
    }
    case "arrow": {
      const arrow: OverlayArrow = {
        id: state.nextId,
        from: { x: cmd.from.x, y: cmd.from.y },
        to: { x: cmd.to.x, y: cmd.to.y },
        label: normalizeLabel(cmd.label),
      };
      return {
        ...state,
        mode,
        arrows: [...state.arrows, arrow],
        nextId: state.nextId + 1,
      };
    }
    case "landmarks": {
      const items: OverlayLandmarkItem[] = cmd.items.map((item) => ({
        id: item.id,
        rect: normalizeRect(item.rect),
        label: normalizeLabel(item.label),
      }));
      return {
        ...state,
        mode,
        landmarks: items,
      };
    }
    case "answer_card": {
      const body = cmd.body.trim();
      if (!body) return { ...state, mode };
      const card: OverlayAnswerCard = {
        id: state.nextId,
        x: cmd.x,
        y: cmd.y,
        title: normalizeLabel(cmd.title),
        body,
      };
      return {
        ...state,
        mode,
        answerCards: [...state.answerCards, card],
        nextId: state.nextId + 1,
      };
    }
    case "pre_click_ripple": {
      const ripple: OverlayRipple = {
        id: state.nextId,
        x: cmd.x,
        y: cmd.y,
        createdAt: nowMs,
      };
      return {
        ...state,
        mode,
        ripples: [...state.ripples, ripple],
        nextId: state.nextId + 1,
      };
    }
    case "clear": {
      return {
        ...state,
        mode,
        marks: [],
        circles: [],
        arrows: [],
        landmarks: [],
        answerCards: [],
        ripples: [],
      };
    }
  }
}

export function applyOverlayMode(state: OverlayState, mode: OverlayMode | null): OverlayState {
  if (state.mode === mode) return state;
  return { ...state, mode };
}

export function removeRipple(state: OverlayState, rippleId: number): OverlayState {
  if (!state.ripples.some((r) => r.id === rippleId)) return state;
  return {
    ...state,
    ripples: state.ripples.filter((r) => r.id !== rippleId),
  };
}

export function pruneExpiredRipples(
  state: OverlayState,
  nowMs: number,
  ttlMs: number = PRE_CLICK_RIPPLE_DURATION_MS,
): OverlayState {
  const active = state.ripples.filter((r) => nowMs - r.createdAt < ttlMs);
  if (active.length === state.ripples.length) return state;
  return { ...state, ripples: active };
}

export function hasActiveAnnotations(state: OverlayState): boolean {
  return (
    state.marks.length > 0 ||
    state.circles.length > 0 ||
    state.arrows.length > 0 ||
    state.landmarks.length > 0 ||
    state.answerCards.length > 0 ||
    state.ripples.length > 0
  );
}

function isFiniteNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function parsePoint(raw: unknown): OverlayPoint | null {
  if (!isRecord(raw)) return null;
  if (!isFiniteNumber(raw.x) || !isFiniteNumber(raw.y)) return null;
  return { x: raw.x, y: raw.y };
}

function parseRect(raw: unknown): OverlayRect | null {
  if (!isRecord(raw)) return null;
  if (
    !isFiniteNumber(raw.x) ||
    !isFiniteNumber(raw.y) ||
    !isFiniteNumber(raw.width) ||
    !isFiniteNumber(raw.height)
  ) {
    return null;
  }
  return { x: raw.x, y: raw.y, width: raw.width, height: raw.height };
}

function parseOptionalMode(raw: unknown): OverlayMode | null | undefined {
  if (raw === undefined) return undefined;
  if (raw === null) return null;
  if (raw === "guide_only" || raw === "controlled") return raw;
  return undefined;
}

function parseOptionalLabel(raw: unknown): string | null | undefined {
  if (raw === undefined || raw === null) return null;
  return typeof raw === "string" ? raw : null;
}

export function parseOverlayModePayload(raw: unknown): OverlayMode | null | undefined {
  if (raw === "guide_only" || raw === "controlled") return raw;
  if (!isRecord(raw) || !("mode" in raw)) return undefined;
  return parseOptionalMode(raw.mode);
}

export function parseOverlayCommand(raw: unknown): DesktopOverlayCommand | null {
  if (!isRecord(raw) || typeof raw.kind !== "string") return null;
  const mode = parseOptionalMode(raw.mode);

  switch (raw.kind) {
    case "mark": {
      const rect = parseRect(raw.rect);
      if (!rect) return null;
      return { kind: "mark", rect, label: parseOptionalLabel(raw.label), mode };
    }
    case "circle": {
      if (!isFiniteNumber(raw.x) || !isFiniteNumber(raw.y) || !isFiniteNumber(raw.radius) || raw.radius <= 0) {
        return null;
      }
      return { kind: "circle", x: raw.x, y: raw.y, radius: raw.radius, label: parseOptionalLabel(raw.label), mode };
    }
    case "arrow": {
      const from = parsePoint(raw.from);
      const to = parsePoint(raw.to);
      if (!from || !to) return null;
      return { kind: "arrow", from, to, label: parseOptionalLabel(raw.label), mode };
    }
    case "landmarks": {
      if (!Array.isArray(raw.items)) return null;
      const items: OverlayLandmarkItem[] = [];
      for (const entry of raw.items) {
        if (!isRecord(entry) || !isFiniteNumber(entry.id)) continue;
        const rect = parseRect(entry.rect);
        if (!rect) continue;
        items.push({ id: entry.id, rect, label: parseOptionalLabel(entry.label) });
      }
      return { kind: "landmarks", items, mode };
    }
    case "answer_card": {
      if (!isFiniteNumber(raw.x) || !isFiniteNumber(raw.y) || typeof raw.body !== "string" || !raw.body.trim()) {
        return null;
      }
      return {
        kind: "answer_card",
        x: raw.x,
        y: raw.y,
        title: parseOptionalLabel(raw.title),
        body: raw.body,
        mode,
      };
    }
    case "pre_click_ripple": {
      if (!isFiniteNumber(raw.x) || !isFiniteNumber(raw.y)) return null;
      return { kind: "pre_click_ripple", x: raw.x, y: raw.y, mode };
    }
    case "clear": {
      return { kind: "clear", mode };
    }
    default:
      return null;
  }
}

/**
 * Parses either the Rust `OverlayCommandEvent` envelope (`{ mode, command }`) or a raw
 * `DesktopOverlayCommand` (`{ kind, ... }`) for backwards compatibility.
 */
export function parseOverlayCommandEvent(raw: unknown): OverlayCommandEvent | null {
  if (isRecord(raw) && "command" in raw) {
    const command = parseOverlayCommand(raw.command);
    if (!command) return null;
    const envelopeMode = parseOptionalMode(raw.mode);
    const mode = envelopeMode !== undefined ? envelopeMode : command.mode;
    return { command, mode };
  }
  const command = parseOverlayCommand(raw);
  if (!command) return null;
  return { command, mode: command.mode };
}

/**
 * Parses an optional snapshot returned by `computer_overlay_state` on initial mount.
 */
export function parseOverlayStateSnapshot(raw: unknown): OverlayStateSnapshot | null {
  if (!isRecord(raw)) return null;
  const mode = parseOptionalMode(raw.mode);
  const commands: DesktopOverlayCommand[] = [];

  const rawList = Array.isArray(raw.commands)
    ? raw.commands
    : Array.isArray(raw.active_commands)
      ? raw.active_commands
      : null;

  if (rawList) {
    for (const entry of rawList) {
      const parsed = parseOverlayCommand(entry);
      if (parsed) commands.push(parsed);
    }
  } else {
    const single = parseOverlayCommand(raw.command ?? raw.last_command);
    if (single) commands.push(single);
  }

  if (mode === undefined && commands.length === 0) return null;
  return { mode, commands };
}

function clamp(value: number, min: number, max: number): number {
  if (max < min) return min;
  return Math.min(Math.max(value, min), max);
}

function estimatePillWidth(labelText: string): number {
  return Math.min(
    MAX_PILL_WIDTH,
    Math.max(44, Math.ceil(labelText.length * ESTIMATED_CHAR_WIDTH + ESTIMATED_PILL_PADDING_X)),
  );
}

export function computeLabelPlacement(
  rect: OverlayRect,
  viewport: ViewportSize,
  labelText: string,
): LabelPlacement {
  const pillWidth = estimatePillWidth(labelText);
  const maxX = Math.max(EDGE_MARGIN, viewport.width - pillWidth - EDGE_MARGIN);
  const x = clamp(rect.x, EDGE_MARGIN, maxX);

  const aboveY = rect.y - ESTIMATED_PILL_HEIGHT - LABEL_GAP;
  if (aboveY >= EDGE_MARGIN) {
    return { x, y: aboveY, placement: "above" };
  }

  const belowY = rect.y + rect.height + LABEL_GAP;
  if (belowY + ESTIMATED_PILL_HEIGHT <= viewport.height - EDGE_MARGIN) {
    return { x, y: belowY, placement: "below" };
  }

  const insideY = clamp(
    rect.y + LABEL_GAP,
    EDGE_MARGIN,
    Math.max(EDGE_MARGIN, viewport.height - ESTIMATED_PILL_HEIGHT - EDGE_MARGIN),
  );
  return { x, y: insideY, placement: "inside" };
}

export function computeArrowMidpoint(
  from: OverlayPoint,
  to: OverlayPoint,
  viewport: ViewportSize,
  labelText: string,
): OverlayPoint {
  const pillWidth = estimatePillWidth(labelText);
  const midX = (from.x + to.x) / 2;
  const midY = (from.y + to.y) / 2;
  const halfWidth = pillWidth / 2;
  const halfHeight = ESTIMATED_PILL_HEIGHT / 2;

  return {
    x: clamp(midX, EDGE_MARGIN + halfWidth, Math.max(EDGE_MARGIN + halfWidth, viewport.width - EDGE_MARGIN - halfWidth)),
    y: clamp(midY, EDGE_MARGIN + halfHeight, Math.max(EDGE_MARGIN + halfHeight, viewport.height - EDGE_MARGIN - halfHeight)),
  };
}

export function computeLandmarkBadgePos(rect: OverlayRect, viewport: ViewportSize): OverlayPoint {
  const idealX = rect.x - BADGE_SIZE * 0.35;
  const idealY = rect.y - BADGE_SIZE * 0.35;
  return {
    x: clamp(idealX, EDGE_MARGIN, Math.max(EDGE_MARGIN, viewport.width - BADGE_SIZE - EDGE_MARGIN)),
    y: clamp(idealY, EDGE_MARGIN, Math.max(EDGE_MARGIN, viewport.height - BADGE_SIZE - EDGE_MARGIN)),
  };
}

export function computeAnswerCardPos(point: OverlayPoint, viewport: ViewportSize): OverlayPoint {
  const cardWidth = 320;
  const cardHeight = 120;
  return {
    x: clamp(point.x, EDGE_MARGIN, Math.max(EDGE_MARGIN, viewport.width - cardWidth - EDGE_MARGIN)),
    y: clamp(point.y, EDGE_MARGIN, Math.max(EDGE_MARGIN, viewport.height - cardHeight - EDGE_MARGIN)),
  };
}
