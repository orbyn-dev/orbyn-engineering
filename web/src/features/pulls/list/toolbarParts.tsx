import { Check, Search } from "lucide-react";
import { type ReactNode } from "react";
import { deriveProjectIdentity } from "../../../product/projects/projectIdentity";
import { viewportBounds } from "../../../ui/usePopover";
import { type CheckKey, type PullState, type ReviewKey } from "../model/pullModel";

export type Kind = "project" | "repository" | "filters" | "sort";

const LEAD_CLEARANCE_PX = 16;
/** Covers the 32px trailing mask fade on narrow horizontal toolbars plus focus-outline clearance. */
const TRAIL_CLEARANCE_PX = 36;
const SUBPIXEL_EPSILON = 0.5;

/**
 * Scrolls a horizontal toolbar row (`.pulls-sels` or `.pulls-tbp`) just enough to keep `target`
 * clear of the leading edge and the 32px trailing mask fade under active root CSS `zoom`.
 */
export function revealToolbarTrigger(target: HTMLElement | null, scroller: HTMLElement | null): void {
  if (!target || !scroller || !scroller.contains(target)) return;
  const trigger = target.closest<HTMLElement>(".pulls-sel, .pulls-pill");
  if (!trigger || !scroller.contains(trigger)) return;

  const overflowX = getComputedStyle(scroller).overflowX;
  if (overflowX !== "" && overflowX !== "auto" && overflowX !== "scroll" && overflowX !== "overlay") return;

  const { scale } = viewportBounds();
  const scrollerRect = scroller.getBoundingClientRect();
  const elRect = trigger.getBoundingClientRect();
  if (scrollerRect.width <= 0 || elRect.width <= 0) return;

  const innerWidth =
    scroller.clientWidth > 0 ? scroller.clientWidth : Math.max(0, scrollerRect.width / scale - scroller.clientLeft);
  if (innerWidth <= 0 || scroller.scrollWidth <= innerWidth) return;

  const viewLeft = scrollerRect.left / scale + scroller.clientLeft;
  const viewRight = viewLeft + innerWidth;
  const compact = innerWidth <= LEAD_CLEARANCE_PX + TRAIL_CLEARANCE_PX;
  const leadPad = compact ? Math.min(4, innerWidth / 4) : LEAD_CLEARANCE_PX;
  const trailPad = compact ? Math.min(4, innerWidth / 4) : TRAIL_CLEARANCE_PX;
  const safeLeft = viewLeft + leadPad;
  const safeRight = viewRight - trailPad;

  const elLeft = elRect.left / scale;
  const elRight = elRect.right / scale;
  let delta = 0;
  if (elLeft < safeLeft - SUBPIXEL_EPSILON) {
    delta = Math.floor(elLeft - safeLeft);
  } else if (elRight > safeRight + SUBPIXEL_EPSILON) {
    const raw = Math.min(elRight - safeRight, elLeft - safeLeft);
    delta = raw > SUBPIXEL_EPSILON ? Math.ceil(raw) : 0;
  }
  if (delta === 0) return;

  const maxLeft = Math.max(0, scroller.scrollWidth - innerWidth);
  const prevLeft = scroller.scrollLeft;
  const nextLeft = Math.min(Math.max(prevLeft + delta, 0), maxLeft);
  if (nextLeft !== prevLeft) scroller.scrollLeft = nextLeft;
}

export const toggle = <T,>(list: readonly T[], value: T): T[] => (list.includes(value) ? list.filter((one) => one !== value) : [...list, value]);

export const STATE_OPTIONS: { value: PullState; label: string }[] = [
  { value: "open", label: "Open" },
  { value: "closed", label: "Closed" },
  { value: "merged", label: "Merged" },
];

export const REVIEW_OPTIONS: { value: ReviewKey; label: string }[] = [
  { value: "approved", label: "Approved" },
  { value: "changes_requested", label: "Changes requested" },
];

export const CHECK_OPTIONS: { value: CheckKey; label: string }[] = [
  { value: "passing", label: "Passing" },
  { value: "failing", label: "Failing" },
  { value: "running", label: "Running" },
];

export function Tick({ on, label, count, wait, lead, onClick }: { on: boolean; label: string; count?: number; wait?: boolean; lead?: ReactNode; onClick(): void }) {
  return (
    <button type="button" role="checkbox" aria-checked={on} className="pulls-mi" onClick={onClick}>
      <span className="pulls-cbx" aria-hidden>
        {on ? wait ? <i className="pulls-wait spin" /> : <Check size={10} strokeWidth={3} /> : null}
      </span>
      {lead}
      {label}
      {count !== undefined ? <span className="pulls-k">{count}</span> : null}
    </button>
  );
}

/** A person's round mark, in the colour their name gives. */
export function Avatar({ name }: { name: string }) {
  const identity = deriveProjectIdentity(name);
  return (
    <span className={`pulls-av project-color-${identity.color}`} aria-hidden>
      {identity.monogram}
    </span>
  );
}

/** The typed text in ink, the rest of the name muted. */
export function Matched({ name, find }: { name: string; find: string }) {
  const at = find ? name.toLowerCase().indexOf(find.toLowerCase()) : -1;
  if (at < 0) return <>{name}</>;
  return (
    <>
      {name.slice(0, at)}
      <span className="pulls-ink">{name.slice(at, at + find.length)}</span>
      {name.slice(at + find.length)}
    </>
  );
}

export function SearchBox({
  placeholder,
  value,
  onChange,
  label,
  inputProps,
}: {
  placeholder: string;
  value: string;
  onChange(next: string): void;
  label: string;
  inputProps?: React.InputHTMLAttributes<HTMLInputElement>;
}) {
  return (
    <div className="pulls-fld pulls-fld-menu">
      <div className="pulls-inp">
        <Search size={14} aria-hidden />
        <input aria-label={label} placeholder={placeholder} value={value} onChange={(event) => onChange(event.target.value)} {...inputProps} />
      </div>
    </div>
  );
}
