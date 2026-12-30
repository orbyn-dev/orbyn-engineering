import { Fragment, useEffect, useLayoutEffect, useRef, type ReactNode, type RefObject } from "react";
import type { ApiFailure } from "../../../api/client";
import { NETWORK_ERROR } from "../../../api/client";
import { routeHref } from "../../../product/state/route";
import { viewportBounds } from "../../../ui/usePopover";
import { Ic } from "../shared/parts";
import { MAX_TEXT, PERMISSIONS_NOTE, SECRET_REFUSED, evidenceWord, leftOutWords } from "./model";
import type { LessonEvidence } from "./types";
import "./lessons.css";

/** The way back above the title, as every Crew settings page draws it. */
export function BackToLessons({ repo }: { repo?: string }) {
  return (
    <div style={{ display: "flex" }}>
      <a
        className="cx-t10r"
        href={routeHref({ name: "settings", section: "crew", crewPage: "lessons", ...(repo ? { repo } : {}) })}
        style={{ marginLeft: "0", whiteSpace: "nowrap", display: "inline-flex", alignItems: "center", gap: "2px", color: "inherit" }}
      >
        <Ic n="left" sm />
        <span style={{ textDecoration: "underline", textUnderlineOffset: "2px" }}>Back to Lessons</span>
      </a>
    </div>
  );
}

/** The page's title: "Crew › Lesson" or "Crew › Add a lesson", with the Preview chip. */
export function LessonHead({ title }: { title: string }) {
  return (
    <h3 style={{ margin: "0", fontSize: "16px", fontWeight: 500, color: "var(--color-text)" }}>
      Crew › {title}
      <span className="cx-cwpv">Preview</span>
    </h3>
  );
}

/** The muted line every card and form ends with. */
export function PermissionsNote() {
  return (
    <p style={{ margin: "2px 0 0", display: "flex", gap: "6px", alignItems: "flex-start", color: "var(--color-muted)", fontSize: "12px", lineHeight: 1.45 }}>
      <Ic n="info" sm />
      <span>{PERMISSIONS_NOTE}</span>
    </p>
  );
}

/** The intro a form carries above its field. */
export function Intro({ children }: { children: ReactNode }) {
  return <p style={{ margin: "0", color: "var(--color-muted)", fontSize: "13px", lineHeight: 1.5 }}>{children}</p>;
}

/** The one form field a lesson's text is written in: the label, the box, and the 300-character count under it. */
export function LessonField({
  value,
  onChange,
  readOnly,
  invalid,
  autoFocus,
}: {
  value: string;
  onChange(value: string): void;
  readOnly?: boolean;
  invalid?: boolean;
  autoFocus?: boolean;
}) {
  return (
    <div className="cx-t12fl">
      <span className="cx-t12lb">Lesson</span>
      <textarea
        className={["cx-t12ip", invalid ? "cx-err" : "", readOnly ? "cx-ro" : ""].filter(Boolean).join(" ")}
        aria-label="Lesson text"
        aria-multiline="true"
        aria-invalid={invalid || undefined}
        aria-readonly={readOnly || undefined}
        value={value}
        readOnly={readOnly}
        autoFocus={autoFocus}
        maxLength={MAX_TEXT}
        onChange={(event) => onChange(event.target.value)}
      />
      <span className="cx-t12lb" style={{ textAlign: "right" }}>
        {value.length} of {MAX_TEXT} characters
      </span>
    </div>
  );
}

/** The pair under a form: what is saved, and Cancel and Save. */
export function FormFoot({
  hint,
  busy,
  onCancel,
  onSave,
  saveLabel,
  saveDisabled,
}: {
  hint: string;
  busy: boolean;
  onCancel(): void;
  onSave(): void;
  saveLabel: string;
  saveDisabled?: boolean;
}) {
  return (
    <div className="cx-editfoot">
      <span className="cx-hint">{hint}</span>
      <span className="cx-acts">
        <button type="button" className="cx-ghost" disabled={busy} onClick={onCancel}>
          Cancel
        </button>
        <button type="button" className="cx-btn" disabled={busy || saveDisabled} aria-busy={busy || undefined} onClick={onSave}>
          {saveLabel}
        </button>
      </span>
    </div>
  );
}

/** A write that failed: the service's own words, or the one sentence a service that is not there earns. */
export function WriteFailure({ title, detail, onRetry, bannerRef }: { title: string; detail: string; onRetry?: () => void; bannerRef?: RefObject<HTMLDivElement | null> }) {
  return (
    <div ref={bannerRef} tabIndex={bannerRef ? -1 : undefined} className="cx-cwbn cx-red" role="alert" style={{ margin: "0", alignItems: "flex-start" }}>
      <Ic n="alert" sm style={{ marginTop: "1px", color: "var(--color-danger)" }} />
      <span className="cx-why">
        <b>{title}</b>
        <span>{detail}</span>
      </span>
      {onRetry ? (
        <span className="cx-acts">
          <button type="button" className="cx-ghost" onClick={onRetry}>
            Try again
          </button>
        </span>
      ) : null}
    </div>
  );
}

/** What a save failure says: the service's message, or the drawn sentence for a service that is not running. */
export function saveFailureDetail(failure: ApiFailure): string {
  return failure.code === NETWORK_ERROR
    ? "Check that the Orbyn service is running. Your changes are still here, and nothing was saved."
    : failure.message;
}

/** The scan's refusal, in the contract's exact sentence: "Not saved:" then the rest of it. */
export function SecretRefused({ bannerRef }: { bannerRef?: RefObject<HTMLDivElement | null> } = {}) {
  const [lead, ...rest] = SECRET_REFUSED.split(": ");
  return (
    <div ref={bannerRef} tabIndex={bannerRef ? -1 : undefined} className="cx-cwbn cx-red" role="alert" style={{ margin: "0", alignItems: "flex-start" }}>
      <Ic n="alert" sm style={{ marginTop: "1px", color: "var(--color-danger)" }} />
      <span>
        <b>{lead}:</b> {rest.join(": ")}
      </span>
    </div>
  );
}

/**
 * The green line after a save: the card it left, with what briefs from now on carry. A lesson the read says is not in the
 * next brief says so instead, rather than claiming briefs it will not reach.
 */
export function Saved({
  kind,
  inNextBrief,
  bannerRef,
}: {
  kind: "added" | "edited";
  inNextBrief: boolean;
  bannerRef?: RefObject<HTMLDivElement | null>;
}) {
  return (
    <div ref={bannerRef} tabIndex={-1} className="cx-cwbn cx-green" role="status" style={{ margin: "0" }}>
      <Ic n="ok" sm />
      <span>
        <b>Saved.</b>{" "}
        {kind === "added" ? "The lesson is on this device. " : "The lesson is changed on this device. "}
        {inNextBrief ? "Briefs that start from now on get this text." : "It is not in the next brief; the card says why."}
      </span>
    </div>
  );
}

/** A lesson that is off: it stays readable and never reaches a brief. */
export function OffBanner() {
  return (
    <div className="cx-cwbn" role="status" style={{ margin: "0" }}>
      <Ic n="info" sm />
      <span>
        <b>This lesson is off.</b> It stays here and does not go into a brief until you turn it on.
      </span>
    </div>
  );
}

/** How many briefs left it out, and what that means: the task started without it and other briefs still get it. */
export function LeftOutBanner({ count }: { count: number }) {
  return (
    <div className="cx-cwbn" role="status" style={{ margin: "0" }}>
      <Ic n="info" sm />
      <span>
        <b>Left out of {leftOutWords(count)}</b> That task started without it. The lesson stays here and goes into other briefs.
      </span>
    </div>
  );
}

/** The promotion the contract refuses while the text names a path: the service would answer 400, and the card says why. */
export function PromoteRefused({ onEdit }: { onEdit(): void }) {
  return (
    <div className="cx-cwbn cx-red" role="alert" style={{ margin: "0", alignItems: "flex-start" }}>
      <Ic n="alert" sm style={{ marginTop: "1px", color: "var(--color-danger)" }} />
      <span className="cx-why">
        <b>Can’t promote this lesson</b>
        <span>It names a path, so it can’t apply to all repositories. Edit the text first.</span>
      </span>
      <span className="cx-acts">
        <button type="button" className="cx-ghost" onClick={onEdit}>
          Edit
        </button>
      </span>
    </div>
  );
}

/** One facts box: its label/value rows, at the card's own 112 px label column or the design's default 96 px. */
export function FactsBox({
  title,
  rows,
  chip,
  column = 96,
}: {
  title?: ReactNode;
  rows: readonly (readonly [string, ReactNode])[];
  chip?: ReactNode;
  column?: number;
}) {
  return (
    <div className="cx-fbx">
      {title ? (
        <h6 aria-level={4}>
          {title}
          {chip ? <span style={{ verticalAlign: "middle", marginLeft: "6px" }}>{chip}</span> : null}
        </h6>
      ) : null}
      <div className="cx-fkv" style={{ gridTemplateColumns: `${column}px minmax(0, 1fr)` }}>
        {rows.map(([label, value]) => (
          <FragmentRow key={label} label={label} value={value} />
        ))}
      </div>
    </div>
  );
}

function FragmentRow({ label, value }: { label: string; value: ReactNode }) {
  return (
    <>
      <span>{label}</span>
      <b>{value}</b>
    </>
  );
}

/** A lesson that graduated into a skill (KC9): a neutral pill paired with a read-only link to the skill file. */
export function LessonSkillPill({ skill }: { skill: string }) {
  return (
    <span className="cx-lsskill">
      <span className="cx-apchip">Added as skill</span>{" "}
      <a
        className="cx-lsskillname"
        href={routeHref({ name: "skills", skill })}
        title={`Open read-only skill file for ${skill}`}
      >
        {skill}
      </a>
    </span>
  );
}

/**
 * One evidence id as its own element: a task opens its crew task page, an escape the Escapes page, and a revert or merge is plain
 * text. Shared by a lesson's card and the proposal screens, so every place that names evidence links it the same way; the
 * shared .cx-t10r class gives the inline link the crew's 24 px target (WCAG 2.2 AA 2.5.8).
 */
export function EvidenceId({ one }: { one: LessonEvidence }) {
  if (one.kind === "task")
    return (
      <a className="cx-t10r" href={routeHref({ name: "crew", tab: "flow", task: one.id })} style={{ color: "var(--color-text)" }}>
        {evidenceWord(one)}
      </a>
    );
  if (one.kind === "escape")
    return (
      <a
        className="cx-t10r"
        href={routeHref({ name: "settings", section: "crew", crewPage: "escapes" })}
        style={{ color: "var(--color-text)" }}
      >
        {evidenceWord(one)}
      </a>
    );
  return <>{evidenceWord(one)}</>;
}

/** The evidence ids as their own elements, joined by ", ": a task opens its crew task page, an escape the Escapes page, and a
 *  revert is plain text. */
export function EvidenceIds({ evidence }: { evidence: readonly LessonEvidence[] }) {
  return (
    <>
      {evidence.map((one, index) => (
        <Fragment key={`${one.kind}:${one.id}`}>
          {index > 0 ? ", " : null}
          <span>
            <EvidenceId one={one} />
          </span>
        </Fragment>
      ))}
    </>
  );
}

const RETRY_SCROLL_CLEARANCE = 12;

function parsePositivePx(value: string): number {
  if (!value) return 0;
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
}

function targetScrollClearance(target: HTMLElement): { start: number; end: number } {
  const style = getComputedStyle(target);
  const outlineWidth = style.outlineStyle === "none" ? 0 : parsePositivePx(style.outlineWidth);
  const outlineOffset = outlineWidth > 0 ? parsePositivePx(style.outlineOffset) : 0;
  const outlinePad = outlineWidth + outlineOffset;
  const marginStart = parsePositivePx(style.scrollMarginBlockStart || style.scrollMarginTop);
  const marginEnd = parsePositivePx(style.scrollMarginBlockEnd || style.scrollMarginBottom);
  return {
    start: Math.max(RETRY_SCROLL_CLEARANCE, marginStart, outlinePad),
    end: Math.max(RETRY_SCROLL_CLEARANCE, marginEnd, outlinePad),
  };
}

function isVerticalScroller(el: HTMLElement): boolean {
  if (el === document.scrollingElement || el === document.documentElement) return false;
  if (el.scrollHeight <= el.clientHeight) return false;
  if (el.classList.contains("settings-scroll")) return true;
  const overflowY = getComputedStyle(el).overflowY;
  return overflowY === "auto" || overflowY === "scroll" || overflowY === "overlay";
}

function computeRevealDelta(
  topLocal: number,
  bottomLocal: number,
  visibleTopLocal: number,
  visibleBottomLocal: number,
  clearance: { start: number; end: number },
): number {
  const needTop = topLocal - clearance.start;
  const needBottom = bottomLocal + clearance.end;
  if (needTop < visibleTopLocal) return needTop - visibleTopLocal;
  if (needBottom > visibleBottomLocal) {
    return Math.min(needBottom - visibleBottomLocal, Math.max(0, needTop - visibleTopLocal));
  }
  return 0;
}

/**
 * Reveals a restored focus target and its focus outline inside both scrollable ancestors (such as
 * `.settings-scroll`) and the zoomed viewport without scrolling when already fully visible.
 */
function revealFocusTarget(target: Element | null) {
  if (!(target instanceof HTMLElement) || target === document.body || target === document.documentElement || !target.isConnected) {
    return;
  }
  const initialRect = target.getBoundingClientRect();
  if (initialRect.width === 0 && initialRect.height === 0) return;

  const { scale, height: viewportHeight } = viewportBounds();
  if (viewportHeight <= 0) return;
  const clearance = targetScrollClearance(target);
  let virtualShiftLocal = 0;

  for (let node = target.parentElement; node; node = node.parentElement) {
    if (!isVerticalScroller(node)) continue;
    const rectBefore = target.getBoundingClientRect();
    const scrollerRect = node.getBoundingClientRect();
    const hasScrollerBox = scrollerRect.width > 0 || scrollerRect.height > 0;
    const visibleTop = hasScrollerBox ? Math.max(scrollerRect.top / scale, 0) : 0;
    const visibleBottom = hasScrollerBox ? Math.min(scrollerRect.bottom / scale, viewportHeight) : viewportHeight;
    if (visibleBottom <= visibleTop) continue;

    const delta = computeRevealDelta(
      rectBefore.top / scale - virtualShiftLocal,
      rectBefore.bottom / scale - virtualShiftLocal,
      visibleTop,
      visibleBottom,
      clearance,
    );
    if (delta === 0) continue;

    const beforeScrollTop = node.scrollTop;
    const maxScrollTop = Math.max(0, node.scrollHeight - node.clientHeight);
    const nextScrollTop = Math.min(maxScrollTop, Math.max(0, beforeScrollTop + delta));
    if (nextScrollTop === beforeScrollTop) continue;
    node.scrollTop = nextScrollTop;
    const actualApplied = node.scrollTop - beforeScrollTop;
    if (actualApplied !== 0) {
      const rectAfter = target.getBoundingClientRect();
      if (rectAfter.top === rectBefore.top && rectAfter.bottom === rectBefore.bottom) {
        virtualShiftLocal += actualApplied;
      }
    }
  }

  const finalRect = target.getBoundingClientRect();
  const remainingDelta = computeRevealDelta(
    finalRect.top / scale - virtualShiftLocal,
    finalRect.bottom / scale - virtualShiftLocal,
    0,
    viewportHeight,
    clearance,
  );
  if (remainingDelta === 0) return;

  const rootScroller = document.scrollingElement instanceof HTMLElement ? document.scrollingElement : null;
  if (rootScroller && rootScroller.scrollHeight > rootScroller.clientHeight) {
    const beforeRootTop = rootScroller.scrollTop;
    const maxRootTop = Math.max(0, rootScroller.scrollHeight - rootScroller.clientHeight);
    const nextRootTop = Math.min(maxRootTop, Math.max(0, beforeRootTop + remainingDelta));
    if (nextRootTop !== beforeRootTop) {
      rootScroller.scrollTop = nextRootTop;
      const actualRootApplied = rootScroller.scrollTop - beforeRootTop;
      if (actualRootApplied !== 0) {
        const afterRootRect = target.getBoundingClientRect();
        if (afterRootRect.top === finalRect.top && afterRootRect.bottom === finalRect.bottom) {
          virtualShiftLocal += actualRootApplied;
        }
      }
    }
  }

  const postRect = target.getBoundingClientRect();
  const stillClipped = computeRevealDelta(
    postRect.top / scale - virtualShiftLocal,
    postRect.bottom / scale - virtualShiftLocal,
    0,
    viewportHeight,
    clearance,
  );
  if (Math.abs(stillClipped) > 0.5) {
    target.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }
}

/**
 * Preserves keyboard focus across a ReadError retry: keeps focus on "Try again" across repeated failures,
 * restores focus synchronously in useLayoutEffect when "Try again" unmounts on recovery, and never steals
 * focus if the user deliberately moved elsewhere during a delayed load.
 */
export function useReadRetryFocus({
  isError,
  refreshing,
  error,
  onRetry,
  onRecover,
}: {
  isError: boolean;
  refreshing: boolean;
  error?: unknown;
  onRetry: () => void;
  onRecover: () => void;
}) {
  const bannerRef = useRef<HTMLDivElement>(null);
  const retryRef = useRef<HTMLButtonElement>(null);
  const pendingRef = useRef(false);
  const movedAwayRef = useRef(false);
  const wasErrorRef = useRef(isError);
  const wasRefreshingRef = useRef(refreshing);
  const prevErrorRef = useRef(error);
  const onRecoverRef = useRef(onRecover);
  useLayoutEffect(() => {
    onRecoverRef.current = onRecover;
  });

  useEffect(() => {
    if (!isError) return;
    const onFocusIn = (event: FocusEvent) => {
      if (!pendingRef.current) return;
      const target = event.target as Node | null;
      if (target) movedAwayRef.current = !bannerRef.current?.contains(target);
    };
    const onPointerDown = (event: PointerEvent) => {
      if (!pendingRef.current) return;
      const target = event.target as Node | null;
      if (!target || !bannerRef.current?.contains(target)) movedAwayRef.current = true;
    };
    document.addEventListener("focusin", onFocusIn);
    document.addEventListener("pointerdown", onPointerDown);
    return () => {
      document.removeEventListener("focusin", onFocusIn);
      document.removeEventListener("pointerdown", onPointerDown);
    };
  }, [isError]);

  useLayoutEffect(() => {
    const wasError = wasErrorRef.current;
    const wasRefreshing = wasRefreshingRef.current;
    const prevError = prevErrorRef.current;
    wasErrorRef.current = isError;
    wasRefreshingRef.current = refreshing;
    prevErrorRef.current = error;
    if (!pendingRef.current || (isError && refreshing)) return;

    const active = document.activeElement;
    const lost = !active || active === document.body || active === document.documentElement || !active.isConnected;
    if (wasError && !isError) {
      pendingRef.current = false;
      const moved = movedAwayRef.current;
      movedAwayRef.current = false;
      if (!moved && lost) {
        onRecoverRef.current();
        revealFocusTarget(document.activeElement);
      }
    } else if (isError && ((wasRefreshing && !refreshing) || (error !== undefined && error !== prevError))) {
      pendingRef.current = false;
      const moved = movedAwayRef.current;
      movedAwayRef.current = false;
      const retry = retryRef.current;
      if (!moved && retry && !retry.disabled && !retry.closest("[hidden], [inert]") && (lost || active === retry)) {
        if (lost) retry.focus({ preventScroll: true });
        revealFocusTarget(document.activeElement);
      }
    }
  }, [isError, refreshing, error]);

  const handleRetry = () => {
    pendingRef.current = retryRef.current !== null && document.activeElement === retryRef.current;
    movedAwayRef.current = false;
    onRetry();
  };

  return { bannerRef, retryRef, handleRetry };
}

export interface ReadErrorProps {
  failure: ApiFailure;
  onRetry: () => void;
  title?: string;
  bannerRef?: RefObject<HTMLDivElement | null>;
  retryRef?: RefObject<HTMLButtonElement | null>;
  retrying?: boolean;
}

/** The one red banner of an unreadable list: nothing was changed here, and the person may try again or copy the error. */
export function ReadError({ failure, onRetry, title = "Can’t read the lessons", bannerRef, retryRef, retrying = false }: ReadErrorProps) {
  const detail = failure.code === NETWORK_ERROR ? failure.message : `${failure.code}: ${failure.message}`;
  const copy = () => {
    try {
      void navigator.clipboard?.writeText(detail).catch(() => undefined);
    } catch {
      /* no clipboard here: the text stays visible below */
    }
  };
  return (
    <div ref={bannerRef} className="cx-cwbn cx-red" style={{ margin: "0" }} role="alert">
      <Ic n="alert" sm />
      <span>
        <b>{title}</b>
        <span style={{ display: "block" }}>Nothing was changed. {detail}</span>
      </span>
      <span className="cx-acts">
        <button type="button" className="cx-ghost" onClick={copy}>
          Copy the error
        </button>
        <button ref={retryRef} type="button" className="cx-btn" aria-busy={retrying || undefined} onClick={onRetry}>
          Try again
        </button>
      </span>
    </div>
  );
}
