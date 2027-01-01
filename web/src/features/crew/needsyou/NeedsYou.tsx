import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type MouseEvent, type ReactNode, type RefCallback } from "react";
import { DecisionTitle } from "./decisions/DecisionTitle";
import { StepWatchCard } from "../stepWatch/StepWatchCard";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { UNAVAILABLE_REASON, unavailable } from "../autopilot/review/Parts";
import { BotFace, type BotRole } from "../bot-faces";
import {
  PLAIN_STATUS,
  botStateForPlainStatus,
  friendlyBotName,
  inferCanonicalBotRole,
  type PlainStatusKey,
} from "../home/crewFormat";
import { resolveConfiguredBotAvatar, useCrewProfiles } from "../home/crewProfileStore";
import { KIND_ONE, type NeedsAction, type NeedsItem, type NeedsKind, type NeedsView } from "./model";
import "./needsyou.css";

const RISK_WORD = { high: "High", medium: "Medium", low: "Low" } as const;
const UNDO_WORD = { easy: "Easy to undo", hard: "Hard to undo" } as const;
const FAILED_KINDS: ReadonlySet<NeedsKind> = new Set(["could_not_start", "could_not_stop", "stopped", "main", "denied"]);
const RAW_BOT_SEGMENT = /^(?:worker|builder|reviewer|designer|researcher|qa|chief(?:_of_staff)?)-[0-9a-f]{4,}$/i;

export function statusKeyOf(kind: NeedsKind): PlainStatusKey {
  return FAILED_KINDS.has(kind) ? "failed" : "waiting";
}

export function botRoleOf(item: NeedsItem): BotRole {
  return inferCanonicalBotRole(item.workerRole ?? item.from ?? item.engine ?? item.kind, "builder");
}

export function scrubFrom(raw: string, fallbackRole: BotRole): string {
  return raw
    .split(" · ")
    .map((part) => {
      const trimmed = part.trim();
      return RAW_BOT_SEGMENT.test(trimmed) || /^sha256:/i.test(trimmed) ? friendlyBotName(trimmed, fallbackRole) : part;
    })
    .join(" · ");
}

/** What an item's action does, and why it cannot yet. With no `act`, every control is disabled with the one reason. */
export interface NeedsActions {
  act?(item: NeedsItem, action: NeedsAction, anchor: HTMLElement, event?: MouseEvent<HTMLButtonElement>): void;
  /** Why this action is off right now, or null when it is on. */
  off?(item: NeedsItem, action: NeedsAction): string | null;
  /** Submits an inline reply to a `crew_ask` question (`item.questionId`). Resolves true on success. */
  answer?(item: NeedsItem, reply: string): Promise<boolean>;
  /** Busy, error and disabled state for an inline reply to a `crew_ask` question. */
  replyState?(item: NeedsItem): { busy: boolean; error: string | null; disabled?: string | null };
  /** Reads the unsent inline reply draft for an ask item when lifted above layout switches. */
  replyDraft?(item: NeedsItem): string;
  /** Updates the unsent inline reply draft for an ask item. */
  setReplyDraft?(item: NeedsItem, value: string): void;
}

/** Stable key isolating unsent inline reply drafts per project, item, and question ID. */
export function replyDraftKey(item: NeedsItem): string | null {
  if (item.kind !== "questions" || !item.questionId) return null;
  return `${item.project ?? ""}\0${item.id}\0${item.questionId}`;
}

/** Updates a keyed draft map immutably, removing cleared drafts so completed asks leave no residue. */
export function updateReplyDrafts(current: Record<string, string>, key: string, value: string): Record<string, string> {
  if (value === "") {
    if (!(key in current)) return current;
    const next = { ...current };
    delete next[key];
    return next;
  }
  if (current[key] === value) return current;
  return { ...current, [key]: value };
}

function InlineQuestionReply({ item, handlers }: { item: NeedsItem; handlers: NeedsActions }) {
  const [localReply, setLocalReply] = useState("");
  if (item.kind !== "questions" || !item.questionId) return null;
  const readDraft = handlers.replyDraft;
  const writeDraft = handlers.setReplyDraft;
  const reply = readDraft && writeDraft ? readDraft(item) : localReply;
  const setReply = (value: string) => {
    if (readDraft && writeDraft) writeDraft(item, value);
    else setLocalReply(value);
  };
  const state = handlers.replyState?.(item);
  const disabledReason = !handlers.answer ? UNAVAILABLE_REASON : state?.disabled ?? null;
  const busy = state?.busy ?? false;
  const blocked = disabledReason !== null || busy;
  const trimmed = reply.trim();
  const submitDisabled = blocked || trimmed.length === 0;
  const who = friendlyBotName(item.workerRole ?? item.from, "builder");
  return (
    <form
      className="ny-reply"
      onSubmit={(event) => {
        event.preventDefault();
        if (submitDisabled || !handlers.answer) return;
        void handlers.answer(item, trimmed).then((ok) => {
          if (ok) setReply("");
        });
      }}
    >
      <div className="ny-reply-row">
        <input
          type="text"
          className="ny-reply-field"
          value={reply}
          onChange={(event) => setReply(event.target.value)}
          placeholder="Answer through Chief of Staff…"
          aria-label={`Answer Chief of Staff about ${who}’s question`}
          disabled={blocked}
          {...(!handlers.answer ? unavailable : disabledReason ? { title: disabledReason, "aria-description": disabledReason } : {})}
        />
        <Button
          type="submit"
          small
          tone="primary"
          busy={busy}
          disabled={submitDisabled}
          {...(!handlers.answer ? unavailable : disabledReason ? { title: disabledReason, "aria-description": disabledReason } : {})}
        >
          Submit
        </Button>
      </div>
      {state?.error ? (
        <p className="ny-reply-err" role="alert">
          {state.error}
        </p>
      ) : null}
    </form>
  );
}

function actionAccessibleName(actionLabel: string, itemTitle: string): string {
  const title = itemTitle.trim();
  if (!title || title === actionLabel) return actionLabel;
  if (title.startsWith(actionLabel) && /^[\s:,—–·-]/.test(title.slice(actionLabel.length))) {
    return title;
  }
  return `${actionLabel}: ${title}`;
}

function ActionButton({ item, action, handlers }: { item: NeedsItem; action: NeedsAction; handlers: NeedsActions }) {
  const reason = handlers.act ? (handlers.off?.(item, action) ?? null) : UNAVAILABLE_REASON;
  const off = !handlers.act || reason !== null;
  const buttonRef = useRef<HTMLButtonElement>(null);
  const activatedRef = useRef(false);
  const restoreFocusRef = useRef(false);
  const prevOffRef = useRef(off);

  useLayoutEffect(() => {
    const wasOff = prevOffRef.current;
    prevOffRef.current = off;
    if (!wasOff && off) {
      if (activatedRef.current || document.activeElement === buttonRef.current) restoreFocusRef.current = true;
      activatedRef.current = false;
    } else if (wasOff && !off && restoreFocusRef.current) {
      restoreFocusRef.current = false;
      const active = document.activeElement;
      if (!active || active === document.body || active === document.documentElement || !active.isConnected) {
        buttonRef.current?.focus();
      }
    } else {
      activatedRef.current = false;
    }
  }, [off]);

  useEffect(() => {
    if (!off || !restoreFocusRef.current) return;
    const cancel = (event: FocusEvent) => {
      if (event.target !== buttonRef.current) restoreFocusRef.current = false;
    };
    document.addEventListener("focusin", cancel);
    return () => document.removeEventListener("focusin", cancel);
  }, [off]);

  return (
    <Button
      ref={buttonRef}
      small
      tone={action.primary ? "primary" : "quiet"}
      aria-label={actionAccessibleName(action.label, item.title)}
      onClick={(event) => {
        activatedRef.current = true;
        handlers.act?.(item, action, event.currentTarget, event);
        queueMicrotask(() => {
          activatedRef.current = false;
        });
      }}
      {...(!handlers.act ? unavailable : reason ? { title: reason, "aria-description": reason } : {})}
      disabled={off}
    >
      {action.label}
    </Button>
  );
}

function disabledApprovalReasons(item: NeedsItem, handlers: NeedsActions): string[] {
  if (item.kind !== "approval" || !handlers.act || !handlers.off) return [];
  const seen = new Set<string>();
  for (const action of item.actions) {
    const reason = handlers.off(item, action)?.trim();
    if (reason) seen.add(reason);
  }
  return [...seen];
}

/** One item of the inbox as a row: bot face, status, what it is, who asked, the risk in words, what waiting costs, and its actions. */
export function NeedsRow({ item, handlers }: { item: NeedsItem; handlers: NeedsActions }) {
  const animated = useUi((state) => state.botAnimations);
  const global = useCrewProfiles((state) => state.global);
  const projectProfile = useCrewProfiles((state) => (item.project ? state.projects[item.project] : undefined));
  if (item.stepWatch) return <li className="sw-inbox" data-request-id={item.id} tabIndex={-1}><StepWatchCard watch={item.stepWatch} /></li>;
  const statusKey = statusKeyOf(item.kind);
  const botRole = botRoleOf(item);
  const avatar = resolveConfiguredBotAvatar(global, projectProfile, botRole, item.workerRole);
  const fromText = scrubFrom(item.from, botRole);
  const disabledReasons = disabledApprovalReasons(item, handlers);
  return (
    <li className="ny-item" data-request-id={item.id} tabIndex={-1} data-kind={item.kind} data-tone={item.lowDisk ? "amber" : undefined} data-low-disk={item.lowDisk ? "true" : undefined}>
      <BotFace role={botRole} faceStyle={avatar.faceStyle} shape={avatar.silhouetteShape} color={avatar.color} sunglasses={avatar.sunglasses} phaseSeed={item.workerRole ?? botRole} state={botStateForPlainStatus(statusKey)} size={24} halo animated={animated} />
      <div className="ny-tt">
        <DecisionTitle item={item}><b>{item.kind === "could_not_start" ? KIND_ONE[item.kind] : item.kind === "could_not_stop" ? `${KIND_ONE[item.kind]}: ${item.title}` : item.title}</b></DecisionTitle>
        <div className="ny-m">
          <span className="ny-status-pill" data-tone={statusKey}>{PLAIN_STATUS[statusKey].label}</span>
          {item.kind === "review" && item.risk ? <span className="ny-tag" data-tone={item.risk === "high" || item.overdue ? "amber" : item.risk === "low" ? "lo" : undefined}>Risk · {RISK_WORD[item.risk]}</span> : null}
          {item.kind === "review" && item.undo ? <span className="ny-tag" data-tone="lo">{UNDO_WORD[item.undo]}</span> : null}
          {item.projectName ? <span>{item.projectName}</span> : null}
          <span>{fromText}</span>
        </div>
        {item.cost ? <div className="ny-cost">{item.cost}</div> : null}
        {item.hint ? <div className="ny-m">{item.hint}</div> : null}
        <InlineQuestionReply item={item} handlers={handlers} />
      </div>
      {item.cleanupHref || item.actions.length > 0 ? (
        <div className="ny-ac">
          {item.cleanupHref ? <a className="btn btn-primary btn-small ny-cleanup" href={item.cleanupHref}>Clean up</a> : null}
          {item.actions.map((action) => <ActionButton key={action.key} item={item} action={action} handlers={handlers} />)}
        </div>
      ) : null}
      {disabledReasons.length > 0 ? <p className="ny-reason">{disabledReasons.join(" · ")}</p> : null}
    </li>
  );
}

/** The 320 px panel's card: kind, status, risk and reversibility, the title, who asked, what waiting costs, and the actions. */
export function NeedsCard({ item, handlers }: { item: NeedsItem; handlers: NeedsActions }) {
  const global = useCrewProfiles((state) => state.global);
  const projectProfile = useCrewProfiles((state) => (item.project ? state.projects[item.project] : undefined));
  if (item.stepWatch) return <li className="sw-inbox" data-request-id={item.id} tabIndex={-1}><StepWatchCard watch={item.stepWatch} /></li>;
  const statusKey = statusKeyOf(item.kind);
  const botRole = botRoleOf(item);
  const avatar = resolveConfiguredBotAvatar(global, projectProfile, botRole, item.workerRole);
  const fromText = scrubFrom(item.engine ?? item.from, botRole);
  const disabledReasons = disabledApprovalReasons(item, handlers);
  // A chip is drawn only for a review item, whose data has a risk and a reversibility.
  const chips = item.kind === "review";
  const kind = [KIND_ONE[item.kind], chips && item.risk ? RISK_WORD[item.risk] : null, chips && item.undo === "hard" ? "hard to undo" : null].filter(Boolean).join(" · ");
  return (
    <li className="ny-card" data-request-id={item.id} tabIndex={-1} data-kind={item.kind} data-tone={item.lowDisk ? "amber" : undefined} data-low-disk={item.lowDisk ? "true" : undefined}>
      <div className="ny-card-head">
        <BotFace role={botRole} faceStyle={avatar.faceStyle} shape={avatar.silhouetteShape} color={avatar.color} sunglasses={avatar.sunglasses} phaseSeed={item.workerRole ?? botRole} state={botStateForPlainStatus(statusKey)} size={24} animated={false} />
        <span className="ny-k">{kind}</span>
        <span className="ny-status-pill" data-tone={statusKey}>{PLAIN_STATUS[statusKey].label}</span>
      </div>
      <DecisionTitle item={item}><span className="ny-t">{item.title}</span></DecisionTitle>
      {item.projectName ? <span className="ny-e">{item.projectName}</span> : null}
      {/* A task that could not start is named by its title, and its reason is the line below: the engine does not take the name's place. */}
      {item.kind === "could_not_start" ? null : <span className="ny-e">{fromText}</span>}
      {item.cost ? <span className="ny-ln">{item.cost}</span> : null}
      {item.hint ? <span className="ny-k">{item.hint}</span> : null}
      <InlineQuestionReply item={item} handlers={handlers} />
      {item.cleanupHref || item.actions.length > 0 ? (
        <div className="ny-ca">
          {item.cleanupHref ? <a className="btn btn-primary btn-small ny-cleanup" href={item.cleanupHref}>Clean up</a> : null}
          {item.actions.map((action) => <ActionButton key={action.key} item={item} action={action} handlers={handlers} />)}
        </div>
      ) : null}
      {disabledReasons.length > 0 ? <p className="ny-reason">{disabledReasons.join(" · ")}</p> : null}
    </li>
  );
}

/** The width, in pixels, of the element: the inbox draws cards below `NARROW`. */
export const NARROW = 480;

export function useNarrow(): [RefCallback<HTMLElement>, boolean] {
  const [narrow, setNarrow] = useState(false);
  const ref = useCallback<RefCallback<HTMLElement>>((element) => {
    if (!element || typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(([entry]) => {
      const width = entry?.contentRect.width ?? 0;
      if (width > 0) setNarrow(width < NARROW);
    });
    watch.observe(element);
    return () => watch.disconnect();
  }, []);
  return [ref, narrow];
}

export interface Chip<K extends string = string> {
  key: K;
  label: string;
  count: number;
}

/** The filter chips, and the sentence that says how the list is ranked. */
export function NeedsBar<K extends string>({ chips, active, onPick, rule, label = "Filter the inbox" }: { chips: Chip<K>[]; active: K; onPick?(next: K): void; rule?: string; label?: string }) {
  return (
    <div className="ny-bar" role="group" aria-label={label}>
      {chips.map((chip) => (
        <button key={chip.key} type="button" className="ny-fil" aria-pressed={active === chip.key} onClick={() => onPick?.(chip.key)} {...(onPick ? {} : unavailable)}>
          {chip.label} {chip.count}
        </button>
      ))}
      {rule ? <span className="ny-rule">{rule}</span> : null}
    </div>
  );
}

/** The sentence at the end of every filter strip. */
export const CHIP_NOTE = "Risk and reversibility only where the item’s data has them";

/** "Needs you 4" and one chip for each kind that has an item. */
export function kindChips(view: NeedsView, total: number): Chip<NeedsKind | "all">[] {
  return [{ key: "all", label: "Needs you", count: total }, ...view.filters.map((one) => ({ key: one.kind, label: one.label, count: one.count }))];
}

type FocusSnapshot =
  | { kind: "reply"; requestId: string; selectionStart: number | null; selectionEnd: number | null; selectionDirection: "forward" | "backward" | "none" | null }
  | { kind: "summary"; requestId: string }
  | { kind: "control"; requestId: string; tag: string; ariaLabel: string | null; text: string | null }
  | { kind: "row"; requestId: string; focusKept: boolean };

function captureFocusSnapshot(el: HTMLElement): FocusSnapshot | null {
  const row = el.closest<HTMLElement>("[data-request-id]");
  if (!row) return null;
  const requestId = row.dataset.requestId;
  if (!requestId) return null;
  if (el === row) return { kind: "row", requestId, focusKept: row.hasAttribute("data-focus-kept") };
  if (el instanceof HTMLInputElement && el.classList.contains("ny-reply-field")) {
    return {
      kind: "reply",
      requestId,
      selectionStart: el.selectionStart,
      selectionEnd: el.selectionEnd,
      selectionDirection: el.selectionDirection,
    };
  }
  if (el.tagName === "SUMMARY") return { kind: "summary", requestId };
  return { kind: "control", requestId, tag: el.tagName, ariaLabel: el.getAttribute("aria-label"), text: el.textContent };
}

function restoreFocusSnapshot(listEl: HTMLOListElement, snap: FocusSnapshot): void {
  const active = document.activeElement;
  if (active && active !== document.body && active !== document.documentElement && active.isConnected) return;
  const row = Array.from(listEl.querySelectorAll<HTMLElement>("[data-request-id]")).find((node) => node.dataset.requestId === snap.requestId);
  if (!row) return;
  if (snap.kind === "row") {
    if (snap.focusKept) {
      row.setAttribute("data-focus-kept", "true");
      row.addEventListener("blur", () => row.removeAttribute("data-focus-kept"), { once: true });
    }
    row.focus({ preventScroll: true });
    return;
  }
  if (snap.kind === "reply") {
    const input = row.querySelector<HTMLInputElement>("input.ny-reply-field");
    if (!input || input.disabled) return;
    input.focus({ preventScroll: true });
    if (snap.selectionStart !== null && snap.selectionEnd !== null) {
      input.setSelectionRange(snap.selectionStart, snap.selectionEnd, snap.selectionDirection ?? undefined);
    }
    return;
  }
  if (snap.kind === "summary") {
    row.querySelector<HTMLElement>("details.ny-preview > summary")?.focus({ preventScroll: true });
    return;
  }
  const controls = Array.from(row.querySelectorAll<HTMLElement>(snap.tag.toLowerCase()));
  const target = controls.find((node) => (snap.ariaLabel ? node.getAttribute("aria-label") === snap.ariaLabel : node.textContent === snap.text));
  target?.focus({ preventScroll: true });
}

/** The inbox's list, as rows or, in a narrow panel, as cards. */
export function NeedsList({ items, unscopedAt, requestId, narrow, handlers: incomingHandlers, label = "Needs you", errors = [], onRetry }: {
  items: NeedsItem[];
  unscopedAt?: number;
  requestId?: string;
  narrow?: boolean;
  handlers: NeedsActions;
  label?: string;
  errors?: string[];
  onRetry?(): void;
}) {
  const list = useRef<HTMLOListElement>(null);
  const focused = useRef<string | null>(null);
  const active = useRef<{ id: string; index: number } | null>(null);
  const [fallbackDrafts, setFallbackDrafts] = useState<Record<string, string>>({});
  const handlers = useMemo<NeedsActions>(() => {
    if (incomingHandlers.replyDraft && incomingHandlers.setReplyDraft) return incomingHandlers;
    return {
      ...incomingHandlers,
      replyDraft: (item) => {
        const key = replyDraftKey(item);
        return key ? (fallbackDrafts[key] ?? "") : "";
      },
      setReplyDraft: (item, value) => {
        const key = replyDraftKey(item);
        if (!key) return;
        setFallbackDrafts((current) => updateReplyDrafts(current, key, value));
      },
    };
  }, [incomingHandlers, fallbackDrafts]);
  const prevNarrow = useRef(narrow);
  const pendingFocus = useRef<FocusSnapshot | null>(null);
  if (prevNarrow.current !== narrow) {
    const activeEl = document.activeElement;
    pendingFocus.current = activeEl instanceof HTMLElement && list.current?.contains(activeEl) ? captureFocusSnapshot(activeEl) : null;
  }
  useLayoutEffect(() => {
    const layoutChanged = prevNarrow.current !== narrow;
    prevNarrow.current = narrow;
    const snap = pendingFocus.current;
    pendingFocus.current = null;
    if (layoutChanged && snap && list.current) restoreFocusSnapshot(list.current, snap);
  }, [narrow]);
  const rememberFocus = () => {
    const id = document.activeElement?.closest<HTMLElement>("[data-request-id]")?.dataset.requestId;
    active.current = id ? { id, index: items.findIndex((item) => item.id === id) } : null;
  };
  useEffect(() => {
    const previous = active.current;
    if (!previous || items.some((item) => item.id === previous.id)) return;
    active.current = null;
    if (document.activeElement !== document.body) return;
    // Keep the next decision in reach without putting focus on a destructive action.
    const rows = list.current?.querySelectorAll<HTMLElement>("[data-request-id]");
    rows?.[Math.min(previous.index, rows.length - 1)]?.focus();
  }, [items]);
  useEffect(() => {
    if (!requestId || !list.current || focused.current === requestId) return;
    // Focusing the original row leaves every approval and input untouched.
    const row = Array.from(list.current.querySelectorAll<HTMLElement>("[data-request-id]"))
      .find((node) => node.dataset.requestId === requestId);
    if (row) {
      row.setAttribute("data-focus-kept", "true");
      row.addEventListener("blur", () => row.removeAttribute("data-focus-kept"), { once: true });
      row.focus();
      focused.current = requestId;
    }
  }, [items, requestId, narrow]);
  return narrow ? (
    <ol ref={list} onFocusCapture={rememberFocus} className="ny-cards" aria-label={label}>
      {errors.map((source) => <SourceErrorRow key={source} source={source} onRetry={onRetry} />)}
      {items.map((item, index) => <Fragment key={item.id}>{index === unscopedAt ? <li role="presentation" className="ny-note">No project assigned</li> : null}<NeedsCard item={item} handlers={handlers} /></Fragment>)}
    </ol>
  ) : (
    <ol ref={list} onFocusCapture={rememberFocus} className="ny-list" aria-label={label}>
      {errors.map((source) => <SourceErrorRow key={source} source={source} onRetry={onRetry} />)}
      {items.map((item, index) => <Fragment key={item.id}>{index === unscopedAt ? <li role="presentation" className="ny-note">No project assigned</li> : null}<NeedsRow item={item} handlers={handlers} /></Fragment>)}
    </ol>
  );
}

/** A live Inbox can offer an action without a second line of text. */
export function NeedsEmpty({ title, children, action }: { title: string; children?: ReactNode; action?: ReactNode }) {
  return (
    <div className="ny-state" role="status">
      <b>{title}</b>
      {children != null ? <p>{children}</p> : null}
      {action}
    </div>
  );
}

/**
 * A source that could not be read: a neutral row at the top of the list (not amber, not red; nothing the person must decide failed),
 * with the rank left empty because it is not counted. The other rows stay. With no `onRetry` (a frame) the button is off.
 */
export function SourceErrorRow({ source, onRetry }: { source: string; onRetry?(): void }) {
  return (
    <li className="ny-item" data-kind="source-error">
      <span className="ny-rk" aria-hidden />
      <div className="ny-tt">
        <b>Can’t read {source}. The rest is shown.</b>
        <div className="ny-m"><span>One source of the inbox did not answer</span></div>
      </div>
      <div className="ny-ac">
        <Button small tone="primary" onClick={onRetry} aria-label={`Try again: ${source}`} {...(onRetry ? {} : unavailable)}>Try again</Button>
      </div>
    </li>
  );
}
