import { useRoute } from "../../../product/state/route";
import { Check, ChevronDown } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { NativeButton } from "../../../ui/native";
import { usePopover, viewportBounds } from "../../../ui/usePopover";
import { useSettingsScope } from "./SettingsScopeContext";

interface Choice { key: string; label: string; path?: string; }

const POPUP_WIDTH = 320;
const POPUP_MIN_WIDTH = 160;
const POPUP_MAX_HEIGHT = 400;
const POPUP_MARGIN = 8;
const POPUP_GAP = 4;
const MIN_ANCHORED_HEIGHT = 120;
const LIST_SCROLL_PADDING = 4;

/** Positions and constrains the scope popup inside the zoomed viewport before paint. */
function placeScopePopup(element: HTMLElement, trigger: HTMLElement) {
  const bounds = viewportBounds();
  const rect = trigger.getBoundingClientRect();
  const anchorLeft = rect.left / bounds.scale;
  const anchorTop = rect.top / bounds.scale;
  const anchorBottom = rect.bottom / bounds.scale;

  const availableWidth = Math.max(0, Math.floor(bounds.width - POPUP_MARGIN * 2));
  const targetWidth = Math.min(POPUP_WIDTH, availableWidth);
  element.style.minWidth = `${Math.min(POPUP_MIN_WIDTH, availableWidth)}px`;
  element.style.maxWidth = `${availableWidth}px`;
  element.style.width = `${targetWidth}px`;

  // Measure natural height at the constrained width before clamping vertically.
  element.style.maxHeight = "none";
  const viewportMaxHeight = Math.max(0, Math.floor(bounds.height - POPUP_MARGIN * 2));
  const spaceBelow = Math.max(0, Math.floor(bounds.height - (anchorBottom + POPUP_GAP) - POPUP_MARGIN));
  const spaceAbove = Math.max(0, Math.floor(anchorTop - POPUP_GAP - POPUP_MARGIN));
  const naturalHeight = Math.max(element.offsetHeight, element.scrollHeight);

  const canAnchor = Math.max(spaceBelow, spaceAbove) >= MIN_ANCHORED_HEIGHT;
  const placeAbove = canAnchor && (naturalHeight > spaceBelow || spaceBelow < MIN_ANCHORED_HEIGHT) && spaceAbove > spaceBelow;
  const maxHeight = Math.min(
    POPUP_MAX_HEIGHT,
    viewportMaxHeight,
    canAnchor ? (placeAbove ? spaceAbove : spaceBelow) : viewportMaxHeight,
  );
  element.style.maxHeight = `${maxHeight}px`;

  const renderedHeight = naturalHeight > 0 ? Math.min(naturalHeight, maxHeight) : maxHeight;
  const rawTop = canAnchor
    ? (placeAbove ? anchorTop - POPUP_GAP - renderedHeight : anchorBottom + POPUP_GAP)
    : anchorBottom + POPUP_GAP;
  const maxTop = Math.max(POPUP_MARGIN, bounds.height - renderedHeight - POPUP_MARGIN);
  element.style.top = `${Math.max(POPUP_MARGIN, Math.min(rawTop, maxTop))}px`;

  const popWidth = Math.min(element.offsetWidth || targetWidth, availableWidth);
  const maxLeft = Math.max(POPUP_MARGIN, bounds.width - popWidth - POPUP_MARGIN);
  element.style.left = `${Math.max(POPUP_MARGIN, Math.min(anchorLeft, maxLeft))}px`;
  element.style.transformOrigin = `${placeAbove ? "bottom" : "top"} left`;
}

/** Reveals the active option inside the popup list without jumping outer page scroll. */
function scrollOptionIntoView(list: HTMLElement | null, optionId: string | undefined) {
  if (!optionId) {
    if (list) list.scrollTop = 0;
    return;
  }
  const option = document.getElementById(optionId);
  if (!option) return;
  const listRect = list?.getBoundingClientRect();
  if (list && listRect && listRect.height > 0) {
    const { scale } = viewportBounds();
    const optionRect = option.getBoundingClientRect();
    const optionTopDelta = (optionRect.top - listRect.top) / scale;
    const optionBottomDelta = (optionRect.bottom - listRect.bottom) / scale;
    if (optionTopDelta < LIST_SCROLL_PADDING) {
      list.scrollTop = Math.max(0, list.scrollTop + optionTopDelta - LIST_SCROLL_PADDING);
    } else if (optionBottomDelta > -LIST_SCROLL_PADDING) {
      list.scrollTop = Math.max(0, list.scrollTop + optionBottomDelta + LIST_SCROLL_PADDING);
    }
    return;
  }
  option.scrollIntoView?.({ block: "nearest" });
}

function ScopePicker({ label, value, options, allLabel, disabled, onSelect }: {
  label: string;
  value: string | undefined;
  options: Choice[];
  allLabel: string;
  disabled: boolean;
  onSelect(value: string | undefined): void;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [highlight, setHighlight] = useState(0);
  const trigger = useRef<HTMLButtonElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const scrollRequested = useRef(false);
  const popupId = useId();
  const listId = useId();
  const popover = usePopover({ kind: "readonly", root: popup, active: open, trigger: () => trigger.current, onClose: () => { setOpen(false); setQuery(""); }, resize: "keep" });
  const searchable = options.length > 6;
  const choices: Choice[] = [{ key: "", label: allLabel }, ...options];
  const needle = searchable ? query.trim().toLocaleLowerCase() : "";
  const visible = choices.filter((choice) => `${choice.label} ${choice.path ?? ""}`.toLocaleLowerCase().includes(needle));
  const activeIndex = visible.length > 0 ? Math.min(highlight, visible.length - 1) : -1;
  const activeOptionId = activeIndex >= 0 ? `${listId}-${activeIndex}` : undefined;
  const choose = (choice: Choice) => { popover.dismiss("select"); onSelect(choice.key === "" ? undefined : choice.key); };

  useLayoutEffect(() => {
    if (!open) return;
    const place = () => {
      const anchor = trigger.current;
      const element = popup.current;
      if (!anchor || !element) return;
      placeScopePopup(element, anchor);
    };
    const onScroll = (event: Event) => {
      if (event.target instanceof Node && popup.current?.contains(event.target)) return;
      place();
    };
    place();
    window.addEventListener("resize", place);
    window.visualViewport?.addEventListener("resize", place);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("resize", place);
      window.visualViewport?.removeEventListener("resize", place);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [open, searchable, query, visible.length]);
  useLayoutEffect(() => {
    if (!open || !scrollRequested.current) return;
    scrollRequested.current = false;
    void query;
    scrollOptionIntoView(searchable ? list.current : popup.current, activeOptionId);
  }, [open, searchable, query, activeOptionId]);
  useEffect(() => {
    if (!open) return;
    if (searchable) search.current?.focus({ preventScroll: true });
    else (popup.current?.querySelector<HTMLElement>('[aria-checked="true"]') ?? popup.current?.querySelector<HTMLElement>('[role="menuitemradio"]'))?.focus({ preventScroll: true });
  }, [open, searchable]);

  return <>
    <button ref={trigger} type="button" className="btn btn-small" disabled={disabled}
      aria-label={`Project scope: ${label}`} aria-haspopup={searchable ? "dialog" : "menu"} aria-expanded={open}
      aria-controls={open ? popupId : undefined}
      onClick={() => {
        if (open) {
          setOpen(false);
          setQuery("");
        } else {
          scrollRequested.current = true;
          setQuery("");
          setHighlight(Math.max(0, choices.findIndex((choice) => choice.key === (value ?? ""))));
          setOpen(true);
        }
      }}>
      {label}<ChevronDown size={14} aria-hidden />
    </button>
    {open ? (
      <div ref={popup} id={popupId} className="popup-menu" style={{ overflowX: "hidden", overflowY: searchable ? "hidden" : "auto" }}
        role={searchable ? "dialog" : "menu"} aria-label="Project scope"
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing) return;
          const isArrow = event.key === "ArrowDown" || event.key === "ArrowUp";
          const isMenuBoundary = !searchable && (event.key === "Home" || event.key === "End");
          if (isArrow || isMenuBoundary) {
            event.preventDefault();
            if (!visible.length) return;
            const next = isArrow
              ? (activeIndex + (event.key === "ArrowDown" ? 1 : -1) + visible.length) % visible.length
              : event.key === "Home" ? 0 : visible.length - 1;
            scrollRequested.current = true;
            setHighlight(next);
            if (!searchable) popup.current?.querySelectorAll<HTMLButtonElement>("[role=menuitemradio]")[next]?.focus({ preventScroll: true });
          } else if (event.key === "Enter" && searchable && activeIndex >= 0 && visible[activeIndex]) {
            event.preventDefault();
            choose(visible[activeIndex]);
          }
        }}>
        {searchable ? <input ref={search} role="combobox" aria-label="Search projects"
          placeholder="Search projects" value={query}
          aria-expanded="true" aria-controls={listId} aria-activedescendant={activeOptionId}
          style={{ width: "100%", minWidth: 0, flexShrink: 0, marginBottom: 4 }}
          onChange={(event) => {
            scrollRequested.current = true;
            setQuery(event.target.value);
            setHighlight(0);
          }} /> : null}
        <div ref={list} id={listId} role={searchable ? "listbox" : "group"} aria-label="Projects"
          style={searchable ? { flex: "1 1 auto", minHeight: 0, overflowY: "auto", overscrollBehavior: "contain", scrollPaddingBlock: 4 } : undefined}>
          {visible.map((choice, index) => (
            <button key={choice.key} id={`${listId}-${index}`} type="button" role={searchable ? "option" : "menuitemradio"}
              aria-selected={searchable ? (value ?? "") === choice.key : undefined}
              aria-checked={!searchable ? (value ?? "") === choice.key : undefined}
              tabIndex={!searchable && index === activeIndex ? 0 : -1}
              style={{ width: "100%", display: "flex", gap: 8, textAlign: "left", padding: 8, background: index === activeIndex ? "var(--color-hover)" : undefined }}
              onPointerMove={() => { if (highlight !== index) setHighlight(index); }} onFocus={() => setHighlight(index)} onClick={() => choose(choice)}>
              <span style={{ flex: 1, minWidth: 0, overflowWrap: "anywhere" }}>{choice.label}{choice.path ? <small style={{ display: "block" }}>{choice.path}</small> : null}</span>
              {(value ?? "") === choice.key ? <Check size={14} aria-hidden style={{ flexShrink: 0 }} /> : null}
            </button>
          ))}
          {!visible.length ? <p role="status" style={{ margin: 0, padding: 8, color: "var(--color-muted)" }}>No matches found.</p> : null}
        </div>
      </div>
    ) : null}
  </>;
}

/** The local project/checkouts axis; remote environment choices are outside this app's scope. */
/** `project` draws the Projects frame: one line saying what applies, then the project picker. */
export function ScopeSentence() {
  const scope = useSettingsScope();
  const route = useRoute();
  const unsupported = route.name === "settings" && route.machine !== undefined;
  if (!scope?.active) return null;
  const groups = scope.catalog?.groups ?? [];
  const selection = scope.query.selection;
  const groupKey = selection?.kind === "project_group" || selection?.kind === "checkout" ? selection.group_key : undefined;
  const selected = groups.find((group) => group.key === groupKey);
  const unavailable = scope.catalog?.selection.kind === "unavailable";
  const checkoutSelection = selection?.kind === "checkout" ? selection : undefined;
  const checkout = checkoutSelection ? selected?.members.find((member) => member.project_id === checkoutSelection.project_id) : undefined;
  const missing = groupKey !== undefined && (!selected || (checkoutSelection && !checkout));
  const projectLabel = unsupported ? "Choose a local project" : unavailable || missing ? "Unavailable project" : checkout?.name ?? selected?.label ?? "All projects";
  // A checkout reached through provenance is narrower than its parent group.
  // Do not mark that group's menu option selected until it is explicitly chosen.
  const pickerValue = checkoutSelection ? checkout?.physical_key ?? `unavailable:${checkoutSelection.project_id}` : groupKey;
  return (
    <div className="settings-scope">
      <div className="settings-scope-line">
        <span>{unsupported ? "Choose a local scope" : "Applying settings for"}</span>
        <ScopePicker label={scope.loading ? "Loading projects…" : projectLabel} value={pickerValue}
          disabled={scope.loading || !scope.catalog} allLabel="All projects"
          options={groups.map((group) => ({ key: group.key, label: group.label,
            path: groups.some((other) => other.key !== group.key && other.label === group.label) ? group.members[0]?.path ?? group.members[0]?.name : undefined }))}
          onSelect={(key) => scope.select(key === undefined ? undefined : { kind: "project_group", group_key: key })} />
      </div>
      {scope.error ? <p role="alert">{scope.error.message} <NativeButton size="sm" onClick={scope.reload}>Retry</NativeButton></p> : null}
      {unsupported ? <p role="status">The linked device is unavailable. Choose a project on this computer to continue.</p>
        : unavailable ? <p role="status">This selection is no longer available. Choose a project or checkout to continue.</p> : null}
    </div>
  );
}
