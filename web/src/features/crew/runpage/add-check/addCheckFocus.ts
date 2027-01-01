import { viewportBounds } from "../../../../ui/usePopover";

export type CheckFieldKey =
  | "proves"
  | "runCommand"
  | "expectExit"
  | "onlyPatterns"
  | "maxFiles"
  | "maxLines"
  | "schemaPath"
  | "instancePath"
  | "url"
  | "expectStatus"
  | "serveCommand"
  | "frame"
  | "baseline"
  | "tolerancePermille"
  | "budgetMax";

export class FieldValidationError extends Error {
  constructor(
    public readonly field: CheckFieldKey,
    message: string,
  ) {
    super(message);
  }
}

export function parseOptionalInt(raw: string, label: string, field: CheckFieldKey, min = 0): number | undefined {
  const trimmed = raw.trim();
  if (trimmed === "") return undefined;
  if (!/^\d+$/.test(trimmed)) throw new FieldValidationError(field, `${label} must be a whole number.`);
  const parsed = Number(trimmed);
  if (!Number.isSafeInteger(parsed) || parsed < min) {
    throw new FieldValidationError(field, `${label} must be at least ${min}.`);
  }
  return parsed;
}

const FIELD_SCROLL_CLEARANCE_PX = 10;

/** Scrolls `.dialog-body` with zoom-safe `viewportBounds().scale` math, falling back to `scrollIntoView` in jsdom. */
export function revealFieldInDialogBody(target: HTMLElement): void {
  const body = target.closest<HTMLElement>(".dialog-body");
  const targetRect = target.getBoundingClientRect();
  const bodyRect = body?.getBoundingClientRect();
  if (!body || !bodyRect || bodyRect.height <= 0 || targetRect.height <= 0) {
    target.scrollIntoView?.({ block: "nearest" });
    return;
  }
  const { scale } = viewportBounds();
  const fieldRect = (target.closest<HTMLElement>(".field") ?? target).getBoundingClientRect();
  const viewTop = bodyRect.top / scale + body.clientTop;
  const viewHeight = body.clientHeight > 0 ? body.clientHeight : Math.max(0, bodyRect.height / scale - body.clientTop);
  const viewBottom = viewTop + viewHeight;
  const elTop = (fieldRect.height > 0 && fieldRect.height / scale <= viewHeight ? fieldRect.top : targetRect.top) / scale;
  const elBottom = targetRect.bottom / scale;
  let delta = 0;
  if (elTop - FIELD_SCROLL_CLEARANCE_PX < viewTop) {
    delta = elTop - FIELD_SCROLL_CLEARANCE_PX - viewTop;
  } else if (elBottom + FIELD_SCROLL_CLEARANCE_PX > viewBottom) {
    delta = Math.min(elBottom + FIELD_SCROLL_CLEARANCE_PX - viewBottom, Math.max(0, elTop - FIELD_SCROLL_CLEARANCE_PX - viewTop));
  }
  if (delta === 0) return;
  const maxTop = body.scrollHeight > body.clientHeight ? body.scrollHeight - body.clientHeight : Infinity;
  body.scrollTop = Math.min(maxTop, Math.max(0, body.scrollTop + delta));
}
