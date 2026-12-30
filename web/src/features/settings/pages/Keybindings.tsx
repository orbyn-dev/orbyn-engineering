import { useCallback, useEffect, useRef, useState } from "react";
import { readKeybindings, resetKeybinding, saveKeybinding } from "../api";
import { inDesktopApp } from "../api";
import type { KeybindingViewRule } from "../../../generated/KeybindingViewRule";
import type { KeybindingsView } from "../../../generated/KeybindingsView";
import { commandLabel, whenClause, whenPhrase } from "./commandLabels";
import { KEYMAP_RELOADED_EVENT, formatShortcut, runHandlers, shortcutForEvent } from "../../../product/shell/shortcuts";
import { sameJson, toFailure, useAsync } from "../../../lib/useAsync";
import { AlertCircle, MoreHorizontal, Pencil, Search } from "lucide-react";
import { IconButton } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { NativeButton, StatusPill } from "../../../ui/native";
import { Menu } from "../../../ui/Menu";
import { viewportBounds } from "../../../ui/usePopover";
import { useUi } from "../../../product/state/ui";
import { ErrorState, Loading } from "../../../product/ui/states";
import { QuickLauncherSettingsSection } from "../../launcher";
import "./keybindings.css";

const CAP_GLYPHS: Record<string, string> = { Enter: "↵", Backspace: "⌫" };

/** One key cap per key: ⌘ ⇧ B on a Mac, Ctrl Shift B elsewhere. */
function keyCaps(rule: string): string[] {
  const text = formatShortcut(rule);
  const mac = text.match(/^([⌘⌃⌥⇧]+)(.+)$/);
  const parts = mac ? [...Array.from(mac[1] ?? ""), mac[2] ?? ""] : text.includes("+") ? text.split(/\+(?=.)/) : [text];
  return parts.map((part) => CAP_GLYPHS[part] ?? part);
}

const load = (signal?: AbortSignal) => readKeybindings(signal);

/**
 * One template for the header and every row, so a body row cannot drift from the header.
 * Action and When each keep a minimum width: a bare `minmax(0, 1fr)` let the Action track
 * collapse to nothing on a narrow window and its label drew over the When column. When
 * wraps inside its own track, and past the room these minimums need, `.kb-scroll` scrolls.
 */
const COLUMNS = "minmax(150px, 1fr) minmax(120px, 230px) 150px minmax(84px, auto)";

/** The service reports a clash under the normalised key (trimmed, lower case); a rule in the file may spell it otherwise. */
const normalisedKey = (key: string) => key.split("+").map((part) => part.trim().toLowerCase()).join("+");
const sameKey = (a: string, b: string) => normalisedKey(a) === normalisedKey(b);

/**
 * A rule the person changed. The service marks a rule written to the file as custom even when it equals the built-in key (what Undo
 * and Reset on a Not set row save back), so a rule on its own default key is not shown as custom.
 */
const isCustom = (rule: KeybindingViewRule) =>
  rule.custom === true && !(rule.default_keys ?? []).some((key) => sameKey(key, rule.key));

/** Stable focus identifier for a command row across shortcut key changes. */
const rowFocusId = (rule: { command: string; when: string | null }) => `${rule.command}\0${rule.when ?? ""}`;

const FOCUS_RING_CLEARANCE_PX = 12;
const DEFAULT_TOAST_CLEARANCE_PX = 112;

interface LocalBox {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

function toLocalBox(rect: DOMRect, scale: number, settledOffsetY = 0): LocalBox {
  return {
    left: rect.left / scale,
    top: rect.top / scale - settledOffsetY,
    right: rect.right / scale,
    bottom: rect.bottom / scale - settledOffsetY,
    width: rect.width / scale,
    height: rect.height / scale,
  };
}

/** Compensates for `@starting-style` / transition vertical offsets so clearance targets the toast's resting top. */
function positiveVerticalOffsetPx(element: HTMLElement): number {
  const style = getComputedStyle(element);
  let y = 0;
  const translate = style.translate?.trim();
  if (translate && translate !== "none") {
    const parts = translate.split(/\s+/);
    const yPart = parts[1];
    if (yPart?.endsWith("px")) {
      const parsed = Number.parseFloat(yPart);
      if (Number.isFinite(parsed) && parsed > 0) y += parsed;
    }
  }
  const transform = style.transform?.trim();
  if (transform && transform !== "none") {
    const matrix = /^matrix\(([^)]+)\)$/.exec(transform)?.[1]?.split(",").map((v) => Number.parseFloat(v.trim()));
    const ty = matrix && matrix.length === 6
      ? matrix[5]
      : Number.parseFloat(/^translateY\(\s*([^)]+)px\s*\)$/.exec(transform)?.[1] ?? "");
    if (ty !== undefined && Number.isFinite(ty) && ty > 0) y += ty;
  }
  return y;
}

function findVerticalScrollContainer(element: HTMLElement): HTMLElement | null {
  let current = element.parentElement;
  while (current) {
    if (current.classList.contains("settings-scroll")) return current;
    const overflowY = getComputedStyle(current).overflowY;
    if ((overflowY === "auto" || overflowY === "scroll" || overflowY === "overlay") && current.scrollHeight > current.clientHeight) {
      return current;
    }
    current = current.parentElement;
  }
  return document.scrollingElement instanceof HTMLElement ? document.scrollingElement : null;
}

function visibleOverlappingToasts(btnBox: LocalBox, scale: number): LocalBox[] {
  const boxes: LocalBox[] = [];
  for (const toast of document.querySelectorAll<HTMLElement>(".toasts .toast")) {
    const rect = toast.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) continue;
    const box = toLocalBox(rect, scale, positiveVerticalOffsetPx(toast));
    if (box.right + FOCUS_RING_CLEARANCE_PX > btnBox.left && box.left - FOCUS_RING_CLEARANCE_PX < btnBox.right) {
      boxes.push(box);
    }
  }
  return boxes;
}

/**
 * Reveals the restored action button inside `.settings-scroll` and ensures it sits clearly
 * above any floating `.toasts` stack (including room for its focus ring) in local CSS pixels.
 */
function scrollActionClearOfToasts(btn: HTMLElement, table: HTMLElement | null, conflictsEl: HTMLElement | null) {
  const { scale } = viewportBounds();
  const scroller = findVerticalScrollContainer(btn);
  const initialBtnBox = toLocalBox(btn.getBoundingClientRect(), scale);
  const scrollerRect = scroller?.getBoundingClientRect();
  const scrollerBox = scrollerRect ? toLocalBox(scrollerRect, scale) : null;
  const initialToasts = visibleOverlappingToasts(initialBtnBox, scale);
  if (table) {
    if (initialToasts.length > 0 && scrollerBox && scrollerBox.height > 0) {
      const minToastTop = Math.min(...initialToasts.map((box) => box.top));
      const clearance = Math.max(
        DEFAULT_TOAST_CLEARANCE_PX,
        Math.ceil(scrollerBox.bottom - minToastTop + FOCUS_RING_CLEARANCE_PX),
      );
      table.style.setProperty("--kb-toast-clearance", `${clearance}px`);
    } else {
      table.style.removeProperty("--kb-toast-clearance");
    }
  }

  btn.scrollIntoView?.({ block: "nearest", inline: "nearest" });

  if (!scroller || !scrollerBox || scrollerBox.height <= 0) return;
  const btnBox = toLocalBox(btn.getBoundingClientRect(), scale);
  if (btnBox.width <= 0 || btnBox.height <= 0) return;

  const overlappingToasts = visibleOverlappingToasts(btnBox, scale);
  if (overlappingToasts.length === 0) return;

  const minToastTop = Math.min(...overlappingToasts.map((box) => box.top));
  const overlap = btnBox.bottom - (minToastTop - FOCUS_RING_CLEARANCE_PX);
  if (overlap <= 0) return;

  const conflictsBox = conflictsEl ? toLocalBox(conflictsEl.getBoundingClientRect(), scale) : null;
  const stickyTopInset = conflictsBox && conflictsBox.height > 0 ? conflictsBox.height : 0;
  const safeTop = scrollerBox.top + stickyTopInset + FOCUS_RING_CLEARANCE_PX;
  const maxShiftUp = Math.max(0, btnBox.top - safeTop);
  const maxScrollAdvance = Math.max(0, scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop);
  const delta = Math.min(overlap, maxShiftUp, maxScrollAdvance);
  if (delta > 0) {
    scroller.scrollTop += delta;
  }
}

/** The same row: one command in one context. */
const sameRow = (a: { command: string; when: string | null }, b: { command: string; when: string | null }) =>
  a.command === b.command && (a.when ?? "") === (b.when ?? "");

/** The listed rules, with each row the page unbound put back where it was while the service does not list it. */
function rowsOf(rules: KeybindingViewRule[], unbound: { rule: KeybindingViewRule; at: number }[]): KeybindingViewRule[] {
  const rows = [...rules];
  for (const one of [...unbound].sort((a, b) => a.at - b.at)) {
    if (!rules.some((rule) => sameRow(rule, one.rule))) rows.splice(Math.min(one.at, rows.length), 0, one.rule);
  }
  return rows;
}

/** Row-scoped Undo metadata kept so keyboard users can reverse a reset or removal from the row menu even after a toast expires. */
interface RowUndoEntry {
  rowId: string;
  command: string;
  when: string | null;
  previousKey: string;
  kind: "reset" | "remove";
  toastId?: number;
}

export function KeybindingsSection() {
  const view = useAsync("keybindings", load, { keep: true });
  const [filter, setFilter] = useState("");
  const filterRef = useRef<HTMLInputElement>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const captureRef = useRef<HTMLButtonElement | null>(null);
  const tableRef = useRef<HTMLDivElement | null>(null);
  const pendingFocus = useRef<{ rowId: string; control: "edit" | "more"; force?: boolean } | null>(null);
  const [focusTick, setFocusTick] = useState(0);
  const requestFocus = (rule: { command: string; when: string | null }, control: "edit" | "more", force = false) => {
    pendingFocus.current = { rowId: rowFocusId(rule), control, force };
    setFocusTick((tick) => tick + 1);
  };
  useEffect(() => { if (editing) captureRef.current?.focus(); }, [editing]);
  const [error, setError] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; rule: KeybindingViewRule; trigger: HTMLButtonElement } | null>(null);
  const [resettingAll, setResettingAll] = useState(false);
  const conflictsRef = useRef<HTMLDivElement | null>(null);
  const prevConflictKeysRef = useRef<Set<string> | null>(null);
  const pushToast = useUi((state) => state.pushToast);
  const dismissToast = useUi((state) => state.dismissToast);
  // The service stops listing a removed built-in key, so the page keeps the rows it unbound itself, where they were, until the page is left.
  const [unbound, setUnbound] = useState<{ rule: KeybindingViewRule; at: number }[]>([]);
  const [rowUndos, setRowUndos] = useState<Record<string, RowUndoEntry>>({});
  const rowUndosRef = useRef<Record<string, RowUndoEntry>>({});
  const putRowUndo = (entry: RowUndoEntry) => {
    const prev = rowUndosRef.current[entry.rowId];
    if (prev?.toastId !== undefined && prev.toastId !== entry.toastId) dismissToast(prev.toastId);
    setRowUndos((rowUndosRef.current = { ...rowUndosRef.current, [entry.rowId]: entry }));
  };
  const clearRowUndo = useCallback((rowId: string) => {
    const prev = rowUndosRef.current[rowId];
    if (!prev) return;
    if (prev.toastId !== undefined) dismissToast(prev.toastId);
    const next = { ...rowUndosRef.current };
    delete next[rowId];
    setRowUndos((rowUndosRef.current = next));
  }, [dismissToast]);
  const clearAllRowUndos = () => {
    Object.values(rowUndosRef.current).forEach((entry) => { if (entry.toastId !== undefined) dismissToast(entry.toastId); });
    setRowUndos((rowUndosRef.current = {}));
  };
  const viewRef = useRef(view);
  viewRef.current = view;
  useEffect(() => {
    const onReloaded = (event: Event) => {
      const detail = event instanceof CustomEvent ? (event.detail as KeybindingsView | null | undefined) : null;
      if (!detail || !Array.isArray(detail.rules)) {
        void viewRef.current.refreshQuietly();
        return;
      }
      const prevData = viewRef.current.data;
      if (prevData && sameJson(prevData, detail)) return;
      if (prevData) {
        for (const entry of Object.values(rowUndosRef.current)) {
          const prevRule = prevData.rules.find((r) => sameRow(r, entry));
          const nextRule = detail.rules.find((r) => sameRow(r, entry));
          if ((prevRule?.key ?? null) !== (nextRule?.key ?? null)) clearRowUndo(entry.rowId);
        }
      }
      setUnbound((now) => now.filter((entry) => !detail.rules.some((rule) => sameRow(rule, entry.rule))));
      viewRef.current.setData(detail);
    };
    window.addEventListener(KEYMAP_RELOADED_EVENT, onReloaded);
    return () => window.removeEventListener(KEYMAP_RELOADED_EVENT, onReloaded);
  }, [clearRowUndo]);
  const conflicts = view.status === "ready" ? view.data.conflicts : null;
  useEffect(() => {
    if (conflicts === null) return;
    const nextKeys = new Set(conflicts.map((conflict) => `${conflict.key}:${conflict.when ?? ""}`));
    const prevKeys = prevConflictKeysRef.current;
    prevConflictKeysRef.current = nextKeys;
    if (prevKeys === null) return;
    if (Array.from(nextKeys).some((key) => !prevKeys.has(key))) {
      conflictsRef.current?.scrollIntoView?.({ block: "nearest" });
    }
  }, [conflicts]);
  useEffect(() => {
    const req = pendingFocus.current;
    if (!req) return;
    pendingFocus.current = null;
    const active = document.activeElement;
    const lost = active === null || active === document.body || active === document.documentElement || !active.isConnected;
    const btn = Array.from(tableRef.current?.querySelectorAll<HTMLButtonElement>(`button[data-kb-action="${req.control}"]`) ?? [])
      .find((entry) => entry.getAttribute("data-kb-row") === req.rowId);
    if (!btn) return;
    if (req.force || lost) btn.focus({ preventScroll: true });
    if (req.force || lost || active === btn) {
      scrollActionClearOfToasts(btn, tableRef.current, conflictsRef.current);
    }
  }, [focusTick, editing, view.data, unbound]);

  const query = filter.trim().toLowerCase();
  const visibleRules = view.status === "ready" ? rowsOf(view.data.rules, unbound).filter((rule) =>
    !rule.remove && [commandLabel(rule.command), rule.command, whenPhrase(rule.when), rule.key, formatShortcut(rule.key)]
      .join(" ").toLowerCase().includes(query)) : [];
  const customRules = view.status === "ready" ? view.data.rules.filter((rule) => !rule.remove && isCustom(rule)) : [];
  const unboundRestorable = view.status === "ready"
    ? unbound.filter((entry) => !view.data.rules.some((rule) => sameRow(rule, entry.rule)) && ((entry.rule.default_keys?.length ?? 0) > 0 || !isCustom(entry.rule)))
    : [];
  const customCount = customRules.length + unboundRestorable.length;
  const menuIsUnbound = menu ? unbound.some((one) => sameRow(one.rule, menu.rule)) : false;
  const menuHasDefault = menu ? ((menu.rule.default_keys?.length ?? 0) > 0 || !isCustom(menu.rule)) : false;
  const menuDefaultKey = menu ? (menu.rule.default_keys?.[0] || (!isCustom(menu.rule) ? menu.rule.key : undefined)) : undefined;
  const menuReset = menuIsUnbound ? menuDefaultKey : menu && isCustom(menu.rule) ? menu.rule.default_keys?.[0] || undefined : undefined;
  const menuUndo = menu ? rowUndos[rowFocusId(menu.rule)] : undefined;

  const undoRowAction = (entry: RowUndoEntry) => {
    saveKeybinding({ key: entry.previousKey, command: entry.command, when: entry.when, remove: false }).then(
      (back) => {
        view.setData(back);
        clearRowUndo(entry.rowId);
        setUnbound((now) => now.filter((one) => !sameRow(one.rule, entry)));
        requestFocus(entry, "more");
        runHandlers("keybindings.reload", "silent");
      },
      (failure: unknown) => setError(toFailure(failure).message),
    );
  };

  const resetToDefault = (rule: KeybindingViewRule) => {
    const previous = rule.key;
    const label = commandLabel(rule.command);
    const rowId = rowFocusId(rule);
    resetKeybinding({ command: rule.command, when: rule.when }).then(
      (next) => {
        const entry: RowUndoEntry = { rowId, command: rule.command, when: rule.when, previousKey: previous, kind: "reset" };
        entry.toastId = pushToast(`Reset ${label} to default`, undefined, {
          label: "Undo",
          run: () => undoRowAction(entry),
        });
        putRowUndo(entry);
        view.setData(next);
        requestFocus(rule, "more");
        runHandlers("keybindings.reload", "silent");
      },
      (failure: unknown) => setError(toFailure(failure).message),
    );
  };

  /** Unbinds a shortcut (built-in or custom). The service stops listing a removed rule, so Undo in the toast or row menu is the way back; no confirm. */
  const removeShortcut = async (rule: KeybindingViewRule) => {
    const label = commandLabel(rule.command);
    const rowId = rowFocusId(rule);
    const at = view.data?.rules.findIndex((one) => sameRow(one, rule)) ?? -1;
    // When removing a custom override of a built-in shortcut, suppress every built-in default key so none reappear.
    const keys = isCustom(rule) && rule.default_keys?.length ? rule.default_keys : [rule.key];
    try {
      let next: KeybindingsView | null = null;
      for (const key of keys) {
        next = await saveKeybinding({ key, command: rule.command, when: rule.when, remove: true });
      }
      if (next) view.setData(next);
      setUnbound((now) => [...now.filter((one) => !sameRow(one.rule, rule)), { rule, at: Math.max(at, 0) }]);
      const entry: RowUndoEntry = { rowId, command: rule.command, when: rule.when, previousKey: rule.key, kind: "remove" };
      entry.toastId = pushToast(`Removed the shortcut for ${label}`, undefined, {
        label: "Undo",
        run: () => undoRowAction(entry),
      });
      putRowUndo(entry);
      requestFocus(rule, "more");
      runHandlers("keybindings.reload", "silent");
    } catch (failure: unknown) {
      setError(toFailure(failure).message);
    }
  };

  /** Saves a built-in key back; the service's own reset keeps a removed default removed, so this is the way back. */
  const putBack = (rule: KeybindingViewRule) => {
    saveKeybinding({ key: rule.key, command: rule.command, when: rule.when, remove: false }).then(
      (back) => {
        view.setData(back);
        clearRowUndo(rowFocusId(rule));
        requestFocus(rule, "more");
        runHandlers("keybindings.reload", "silent");
        setUnbound((now) => now.filter((one) => !sameRow(one.rule, rule)));
      },
      (failure: unknown) => setError(toFailure(failure).message),
    );
  };

  const capture = (event: React.KeyboardEvent, command: string, when: string | null) => {
    const key = shortcutForEvent(event);
    if (key === null) return;
    event.preventDefault();
    if (event.key === "Escape") {
      requestFocus({ command, when }, "edit", true);
      setEditing(null);
      return;
    }
    requestFocus({ command, when }, "edit", true);
    setEditing(null);
    saveKeybinding({ key, command, when, remove: false }).then(
      (next) => {
        view.setData(next);
        clearRowUndo(rowFocusId({ command, when }));
        requestFocus({ command, when }, "edit");
        runHandlers("keybindings.reload", "silent");
        setUnbound((now) => now.filter((one) => !sameRow(one.rule, { command, when })));
      },
      (failure: unknown) => setError(toFailure(failure).message),
    );
  };

  const resetAllCustom = async () => {
    let latest: KeybindingsView | null = null;
    try {
      for (const rule of customRules) {
        latest = await resetKeybinding({ command: rule.command, when: rule.when });
      }
      for (const entry of unboundRestorable) {
        const key = entry.rule.default_keys?.[0] || entry.rule.key;
        latest = await saveKeybinding({ key, command: entry.rule.command, when: entry.rule.when, remove: false });
      }
      if (latest) view.setData(latest);
      clearAllRowUndos();
      setUnbound((now) => now.filter((entry) => !unboundRestorable.some((restored) => sameRow(restored.rule, entry.rule))));
      runHandlers("keybindings.reload", "silent");
      setError(null);
      pushToast("Reset all shortcuts to defaults");
    } catch (failure: unknown) {
      if (latest) {
        view.setData(latest);
        runHandlers("keybindings.reload", "silent");
      }
      throw failure;
    }
  };

  const rowCounts = new Map<string, number>();
  const rowKeys = visibleRules.map((rule) => {
    const rowId = rowFocusId(rule);
    const occurrence = rowCounts.get(rowId) ?? 0;
    rowCounts.set(rowId, occurrence + 1);
    return occurrence === 0 ? rowId : `${rowId}\0${occurrence}`;
  });

  return (
    <>
      <QuickLauncherSettingsSection />
      <div className="kb-toolbar">
        <label className="set-find">
          <Search size={13} aria-hidden />
          <input ref={filterRef} aria-label="Filter keybindings" placeholder="Find a shortcut" value={filter} onChange={(event) => setFilter(event.target.value)} />
        </label>
        {customCount > 0 ? (
          <NativeButton size="sm" onClick={() => setResettingAll(true)}>Reset all</NativeButton>
        ) : null}
      </div>
      <p className="setting-line-desc">
        {inDesktopApp()
          ? `${formatShortcut("mod+w")} is reserved: it never closes the window.`
          : `A browser closes the tab on ${formatShortcut("mod+w")}, so its bindings here also answer to ${formatShortcut("alt+w")}.`}
      </p>
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
      {view.status === "loading" ? (
        <Loading label="Loading keybindings" rows={6} />
      ) : view.status === "error" ? (
        <ErrorState title="Couldn't load keybindings" failure={view.error} onRetry={view.reload} />
      ) : (
        <>
          {view.data.issues.length ? (
            <>
              <p className="banner banner-err" role="alert">
                <AlertCircle size={13} aria-hidden />
                {view.data.issues.length} {view.data.issues.length === 1 ? "problem" : "problems"} in keybindings.json. The other shortcuts still work.
              </p>
              <div className="set-card set-issues">
                {view.data.issues.map((issue) => <span key={issue}>{issue}</span>)}
              </div>
            </>
          ) : null}
          {view.data.conflicts.length > 0 ? (
            <div ref={conflictsRef} className="kb-conflicts" role="alert">
              {view.data.conflicts.map((conflict) => (
                <p key={`${conflict.key}:${conflict.when ?? ""}`} className="banner banner-warn">
                  <AlertCircle size={13} aria-hidden />
                  {conflict.commands.map(commandLabel).join(" and ")} both use {keyCaps(conflict.key).join("")}{whenClause(conflict.when) ? ` ${whenClause(conflict.when)}` : ""}.
                </p>
              ))}
            </div>
          ) : null}
          <div className="kb-scroll">
            <div ref={tableRef} className="set-tbl kb-table" role="table" aria-label="Keybindings">
              <div className="set-tr h" role="row" style={{ gridTemplateColumns: COLUMNS }}>
                <span role="columnheader">Action</span><span role="columnheader">When</span><span role="columnheader">Shortcut</span><span role="columnheader" />
              </div>
              {visibleRules.map((rule, idx) => {
                  const off = unbound.some((one) => sameRow(one.rule, rule)) && !view.data.rules.some((one) => sameRow(one, rule));
                  const defaultKey = rule.default_keys?.[0] || (!isCustom(rule) ? rule.key : undefined);
                  const id = rowKeys[idx]!;
                  const rowId = rowFocusId(rule);
                  const clash = off ? undefined : view.data.conflicts.find((conflict) => sameKey(conflict.key, rule.key) && ((conflict.when ?? "") === (rule.when ?? "") || !rule.when?.trim()) && conflict.commands.includes(rule.command));
                  return (
                    <div key={id} role="row" className="set-tr" style={{ gridTemplateColumns: COLUMNS }}>
                      <span role="cell" title={rule.command}>{commandLabel(rule.command)}</span>
                      <span role="cell" className="t3" title={rule.when ?? undefined}>{whenPhrase(rule.when)}</span>
                      <span role="cell">
                        {editing === id ? <button type="button" className="btn btn-small" ref={captureRef}
                          onKeyDown={(event) => capture(event, rule.command, rule.when)} onBlur={() => setEditing(null)}>Press keys…</button>
                          : off ? <span className="kb-shortcut"><span className="t3">Not set</span>{defaultKey ? <small className="t3">Default: {formatShortcut(defaultKey)}</small> : null}</span>
                          : <span className="kb-shortcut">
                              <span className="keycaps" aria-label={formatShortcut(rule.key)}>{keyCaps(rule.key).map((cap, at) => <span key={at} className={clash ? "kc warn" : "kc"} aria-hidden>{cap}</span>)}</span>
                              {isCustom(rule) ? <StatusPill tone="idle" label="Custom" /> : null}
                            </span>}
                      </span>
                      <span role="cell" className="kb-actions">
                        <IconButton label={`Change shortcut for ${commandLabel(rule.command)}`} data-kb-row={rowId} data-kb-action="edit" onClick={() => setEditing(id)}><Pencil size={13} aria-hidden /></IconButton>
                        <IconButton
                          label={`More for ${commandLabel(rule.command)}`}
                          aria-haspopup="menu"
                          data-kb-row={rowId}
                          data-kb-action="more"
                          onClick={(event) => {
                            const trigger = event.currentTarget;
                            const box = trigger.getBoundingClientRect();
                            setMenu({ x: box.left, y: box.bottom + 4, rule, trigger });
                          }}
                        >
                          <MoreHorizontal size={13} aria-hidden />
                        </IconButton>
                      </span>
                    </div>
                  );
                })}
            </div>
          </div>
          {query && visibleRules.length === 0 ? (
            <div className="kb-toolbar">
              <span role="status">No matching shortcuts.</span>
              <NativeButton size="sm" onClick={() => { setFilter(""); filterRef.current?.focus(); }}>Clear filter</NativeButton>
            </div>
          ) : null}
          {menu ? (
            <Menu
              x={menu.x}
              y={menu.y}
              trigger={menu.trigger}
              label="Keybinding actions"
              onClose={() => setMenu(null)}
              items={[...(menuUndo ? [{
                label: menuUndo.kind === "reset" ? "Undo reset" : "Undo remove",
                shortcut: formatShortcut(menuUndo.previousKey),
                onSelect: () => undoRowAction(menuUndo),
              }] : []), {
                label: "Copy id",
                separatorBefore: menuUndo !== undefined,
                onSelect: () => void navigator.clipboard?.writeText(menu.rule.command).then(() => pushToast(`Copied ${menu.rule.command}`)),
              }, ...(menuIsUnbound ? [] : [{
                label: "Remove shortcut",
                onSelect: () => void removeShortcut(menu.rule),
              }]), {
                label: "Reset to default",
                disabled: menuReset === undefined,
                title: menuReset === undefined ? (menuHasDefault ? "Already the default" : "No built-in default") : undefined,
                shortcut: menuReset === undefined ? undefined : formatShortcut(menuReset),
                onSelect: () => {
                  if (menuReset === undefined) return;
                  if (menuIsUnbound) putBack({ ...menu.rule, key: menuReset });
                  else resetToDefault(menu.rule);
                },
              }]}
            />
          ) : null}
          <div className="set-stored"><span className="t3">Stored in</span><span className="set-path mono" title={view.data.path}>{view.data.path}</span></div>
          {resettingAll ? (
            <ConfirmDialog
              title="Reset all custom shortcuts?"
              confirmLabel="Reset all"
              cancelFocus
              onConfirm={resetAllCustom}
              onClose={() => setResettingAll(false)}
            >
              <p>
                Reset your custom shortcuts to their defaults? This restores{" "}
                {customCount === 1 ? "1 changed shortcut" : `${customCount} changed shortcuts`} (and any removed in this session); edit keybindings.json for shortcuts removed earlier.
              </p>
            </ConfirmDialog>
          ) : null}
        </>
      )}
    </>
  );
}
