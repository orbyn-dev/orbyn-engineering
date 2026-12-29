import { SCOPE_LINE_SECTIONS, SettingsScopeProvider } from "./rows/SettingsScopeContext";
import { ScopeSentence } from "./rows/ScopeSentence";
import { SettingRowIds } from "./rows/SettingRow";
import { rowKeyForSettingId, settingsLink } from "./settingsLink";
import { SETTINGS, searchSettings, settingSearchId } from "./settingsSearch";
import { usePlannerAccess } from "./sections/connected-apps/PlannerConnection";
import { api } from "./api";
import { onShellChange } from "./api";
import { useAsync } from "../../lib/useAsync";
import { LEGACY_SETTINGS_HASH_RE, canonicalSettingsSection, navigate, redirect, routeHref, useRoute, type AnySettingsSection, type SettingsSection } from "../../product/state/route";
import { isMacClient } from "../../lib/platform";
import { ArrowLeft, ChevronRight, Search, X } from "lucide-react";
import { Component, useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useNarrowPage } from "./useNarrowPage";
import { SettingsPanelList } from "./nav/SettingsPanelList";
import { groups } from "./nav/settingsGroups";
import { SidebarRail } from "../../product/shell/SidebarRail";
import { useUi } from "../../product/state/ui";
import { NativeButton } from "../../ui/native";
import { resolveSettingsSectionPanel } from "./registry/settingsPanelRegistry";

export const labels: Record<SettingsSection, string> = {
  general: "General",
  crew: "Crew & Bots",
  providers: "Providers & Models",
  projects: "Projects",
  keybindings: "Keybindings",
  safety: "Permissions & Safety",
  secrets: "Vault",
  maintenance: "System",
};

const groupOf = new Map(groups.flatMap(({ label, sections }) => sections.map((section) => [section, label] as const)));
const aliases: Partial<Record<SettingsSection, readonly string[]>> = {
  general: ["appearance", "theme", "chat", "threads", "notifications"],
  crew: ["crew", "bot", "bots", "agent", "agents", "team"],
  providers: ["providers", "models", "engines", "ai", "harness", "orbyn harness", "api key", "openai", "anthropic", "deepseek", "deepseek api", "gemini", "gemini api", "openrouter", "ollama", "local model", "custom endpoint", "mcp", "pr", "prs", "git", "diff", "diffs", "worktree", "worktrees", "source control"],
  projects: ["projects", "project", "workspaces", "workspace", "base directory", "actions"],
  keybindings: ["shortcut", "shortcuts", "keybindings", "keyboard shortcuts", "hotkeys", "quick launcher"],
  safety: ["permissions", "safety", "guardrails", "computer use", "tcc", "blocklist"],
  secrets: ["vault", "keychain", "secrets", "secret", "api token", "env secret", "redaction", "masking", "privacy"],
  maintenance: ["about", "maintenance", "system", "updates", "version", "licences", "licenses", "account", "sync"],
};

/** Per-section error boundary: shows an unavailable fallback without unmounting SettingsPage. */
export class SettingsPanelBoundary extends Component<
  { section: SettingsSection; children: ReactNode },
  { failed: boolean }
> {
  override state = { failed: false };
  static getDerivedStateFromError = () => ({ failed: true });
  override render() {
    return this.state.failed ? (
      <div className="settings-note" role="status" data-settings-panel-fallback="unavailable">
        <span>Unable to render “{labels[this.props.section]}” settings right now.</span>
      </div>
    ) : this.props.children;
  }
}

/** Settings fill the main area of the frame: the 8 top-level sections on the left, the open section on the right. */
export function SettingsPage({ section, unknown, row, onClose }: { section: AnySettingsSection | null; unknown?: string; row?: string; onClose(): void }) {
  const normalized = section ? canonicalSettingsSection(section) : null;
  return <SettingsScopeProvider section={normalized ?? "general"}><SettingsPageContent section={normalized} unknown={unknown} row={row} onClose={onClose} /></SettingsScopeProvider>;
}

/** Legacy row addresses and non-search section anchors preserved for jump links. */
const LEGACY_ADDRESS_ROWS: readonly [string, string][] = [
  ["providers/harness-default-model", "harness-status"],
  ["providers/index-head", "providers-index-head"],
];

/** The rows an address can name: `general/word-wrap` is the row `chat-word-wrap`. A Map, so a key such as `constructor` finds nothing. */
const ADDRESS_ROWS = new Map<string, string>([
  ...LEGACY_ADDRESS_ROWS,
  ...SETTINGS.flatMap((item) => {
    const rowKey = rowKeyForSettingId(item.id);
    return rowKey ? [[`${item.section}/${rowKey}`, item.id] as [string, string]] : [];
  }),
]);

/** Conditional child rows fall back to their controlling parent row when hidden by the active mode/theme. */
const FALLBACK_TARGETS: Readonly<Record<string, string>> = {
  "appearance-dark-theme": "appearance-theme",
  "appearance-light-theme": "appearance-theme",
  "source-control-branch-name-instructions": "source-control-branch-naming",
};

/** A page name from an address, as the note shows it: plain text, shortened. */
const shown = (name: string) => (name.length > 40 ? `${name.slice(0, 40)}…` : name);

function SettingsPageContent({ section, unknown, row: addressRow, onClose }: { section: SettingsSection | null; unknown?: string; row?: string; onClose(): void }) {
  const route = useRoute();
  useEffect(() => {
    if (route.name === "settings" && LEGACY_SETTINGS_HASH_RE.test(window.location.hash)) {
      redirect(route);
    }
  }, [route]);
  const sectionRoute = (next: SettingsSection, id?: string) => settingsLink(route, next, id);
  const ref = useRef<HTMLElement | null>(null);
  const [measure, narrow] = useNarrowPage();
  const setRef = useCallback((element: HTMLElement | null) => { ref.current = element; return measure(element); }, [measure]);
  const collapsed = useUi((state) => state.sidebarCollapsed);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [activeSearchIndex, setActiveSearchIndex] = useState(0);
  const [narrowSearchOpen, setNarrowSearchOpen] = useState(false);
  const [stripCanScrollLeft, setStripCanScrollLeft] = useState(false);
  const [stripCanScrollRight, setStripCanScrollRight] = useState(false);
  const searchInput = useRef<HTMLInputElement>(null);
  const narrowSearchBtn = useRef<HTMLButtonElement>(null);
  const narrowStrip = useRef<HTMLElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  const pendingNoteDismissFocus = useRef(false);
  const focusSearch = useRef(false);
  const searchFocused = useRef(false);
  const restoreSearchFocus = useRef(false);
  const navId = useId();
  const narrowSearchId = useId();
  const searchMenuId = useId();
  const [target, setTarget] = useState<{ id: string; anchor?: boolean } | null>(null);
  const shell = useAsync("settings-search-shell", (signal, how) => api.shell(signal, how.force), { keep: true });
  // A row that exists only on macOS is left out of search elsewhere, so a result never lands on a missing row.
  const info = useAsync("environment-identity", (signal) => api.info(signal));
  const current: SettingsSection = section ?? "general";
  const unavailableRow = Boolean(section && addressRow && !ADDRESS_ROWS.has(`${section}/${addressRow}`));
  const unavailableCrew = section === "crew" && route.name === "settings" && route.unknownCrewPage;
  const note = unknown !== undefined
    ? { key: `unknown:${unknown}`, text: `There is no setting called “${shown(unknown)}” in this app. Showing General instead.` }
    : unavailableRow && section ? { key: `row:${section}:${addressRow}`, text: `This setting is unavailable. Showing ${labels[section]} instead.` }
    : unavailableCrew ? { key: "crew-page", text: "This Crew page is unavailable. Showing its parent page instead." }
    : null;
  const { Component: View } = resolveSettingsSectionPanel(current);
  const closeNarrowSearch = useCallback((returnFocus = false) => {
    searchFocused.current = false;
    restoreSearchFocus.current = returnFocus;
    setNarrowSearchOpen(false);
    setQuery("");
    setActiveSearchIndex(0);
  }, []);
  // The category strip and docked sidebar mount different inputs at the breakpoint.
  useLayoutEffect(() => {
    if (!narrow) setNarrowSearchOpen(false);
    else if (searchFocused.current) setNarrowSearchOpen(true);
  }, [narrow]);
  useLayoutEffect(() => {
    if (searchFocused.current) searchInput.current?.focus();
  }, [narrow, narrowSearchOpen]);
  useEffect(() => {
    setNarrowSearchOpen(false);
  }, [current]);
  useEffect(() => {
    if (!narrow || narrowSearchOpen || !restoreSearchFocus.current) return;
    restoreSearchFocus.current = false;
    narrowSearchBtn.current?.focus();
  }, [narrow, narrowSearchOpen]);
  useEffect(() => {
    if (!narrow || !narrowSearchOpen) return;
    if (!focusSearch.current) return;
    focusSearch.current = false;
    searchInput.current?.focus();
    searchInput.current?.select();
  }, [narrow, narrowSearchOpen]);
  const noteKey = note?.key ?? null;
  useEffect(() => {
    if (!pendingNoteDismissFocus.current || (noteKey !== null && dismissed !== noteKey)) return;
    pendingNoteDismissFocus.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      titleRef.current?.focus({ preventScroll: true });
    }
  }, [dismissed, noteKey]);
  // Escape closes settings from anywhere, unless a dialog, menu or field is handling its own.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.defaultPrevented) return;
      if (event.key.toLowerCase() === "f" && (event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey &&
        !document.querySelector('dialog[open], [role="dialog"]')) {
        event.preventDefault();
        if (narrow && !narrowSearchOpen) {
          focusSearch.current = true;
          setNarrowSearchOpen(true);
          return;
        }
        searchInput.current?.focus();
        searchInput.current?.select();
        return;
      }
      if (event.key !== "Escape") return;
      // A dialog or an open shell sidebar drawer owns Escape before the Settings page behind it.
      if (document.querySelector('dialog[open], .shell[data-drawer="open"]')) return;
      const target = event.target;
      if (target instanceof Element) {
        if (target.closest('dialog[open], [role="dialog"], [role="menu"], [role="listbox"], [role="combobox"], [contenteditable="true"]')) return;
        if (target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) return;
        if (target instanceof HTMLInputElement && !["checkbox", "radio", "range", "button"].includes(target.type)) return;
      }
      event.preventDefault();
      if (narrow && narrowSearchOpen) {
        closeNarrowSearch(true);
        return;
      }
      onClose();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [onClose, narrow, narrowSearchOpen, closeNarrowSearch]);

  const term = query.normalize("NFKC").trim().toLocaleLowerCase();
  const sectionResults = groups.flatMap((group) => group.sections).filter((entry) =>
    groupOf.get(entry)?.toLocaleLowerCase() === term || aliases[entry]?.includes(term) || (!/^prs?$/.test(term) && labels[entry].toLocaleLowerCase().includes(term)));
  // A shell-changed event reads past any read in flight: that answer may hold the older facts.
  const reloadShell = shell.reloadNow;
  useEffect(() => onShellChange(reloadShell), [reloadShell]);
  const plannerAccess = usePlannerAccess();
  const results = useMemo(() => {
    const available = new Set<"cli" | "accessibility">();
    if (shell.data?.facts?.cli) available.add("cli");
    for (const permission of shell.data?.facts?.permissions ?? []) {
      if (permission.id === "accessibility") available.add(permission.id);
    }
    return searchSettings(query, shell.data?.attached === true, available, info.data?.platform === "macos", plannerAccess);
  }, [query, shell.data, info.data, plannerAccess]);

  // An address that names a row on the open page: reveal it, and ring it until the next click or key.
  useEffect(() => {
    const id = section && addressRow !== undefined && section === current ? ADDRESS_ROWS.get(`${section}/${addressRow}`) : undefined;
    if (id) setTarget({ id, anchor: true });
    else setTarget((now) => (now?.anchor ? null : now));
  }, [section, addressRow, current]);

  useEffect(() => {
    if (!target) return;
    const page = ref.current;
    if (!page) return;
    let frame = 0;
    let finished = false;
    let ringed: HTMLElement | null = null;
    let layout: ResizeObserver | undefined;
    const stopFollowing = () => {
      layout?.disconnect();
      layout = undefined;
      page.removeEventListener("wheel", stopFollowing, true);
      page.removeEventListener("touchmove", stopFollowing, true);
    };
    const unring = () => {
      stopFollowing();
      ringed?.removeAttribute("data-anchored");
      document.removeEventListener("pointerdown", unring, true);
      document.removeEventListener("keydown", unring, true);
      ringed?.removeEventListener("blur", unring);
      ringed = null;
    };
    const reveal = () => {
      if (finished) return;
      const fallbackId = FALLBACK_TARGETS[target.id];
      const row = page.querySelector<HTMLElement>(`[id="${target.id}"]`)
        ?? (fallbackId ? page.querySelector<HTMLElement>(`[id="${fallbackId}"]`) : null);
      if (!row) return;
      row.dispatchEvent(new Event("reveal-setting", { bubbles: true }));
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        if (row.closest("[hidden]")) return;
        const scroller = row.closest(".settings-scroll");
        const initialBounds = scroller?.getBoundingClientRect();
        const initialBox = row.getBoundingClientRect();
        const isTall = Boolean(initialBounds && initialBounds.height > 0 && initialBox.height > initialBounds.height);
        row.scrollIntoView?.({ block: isTall ? "start" : "center" });
        row.focus({ preventScroll: true });
        // Preferences above and below a linked row can finish loading after the first scroll.
        const body = row.closest(".settings-body");
        if (scroller && body && typeof ResizeObserver !== "undefined") {
          layout = new ResizeObserver(() => {
            if (ringed !== row) return;
            const bounds = scroller.getBoundingClientRect();
            const box = row.getBoundingClientRect();
            if (bounds.height > 0 && box.height > bounds.height) {
              if (box.top < bounds.top || box.top > bounds.bottom - 44) {
                row.scrollIntoView?.({ block: "start" });
              }
            } else if (box.height <= bounds.height && (box.top < bounds.top || box.bottom > bounds.bottom)) {
              row.scrollIntoView?.({ block: "center" });
            }
          });
          layout.observe(body);
          layout.observe(scroller);
          page.addEventListener("wheel", stopFollowing, { capture: true, passive: true });
          page.addEventListener("touchmove", stopFollowing, { capture: true, passive: true });
        }
        // The route's own focus handoff (useRouteFocus) runs when the lazily loaded screen turns ready, which can be after this:
        // it leaves a focused row that says it was put there on purpose.
        row.setAttribute("data-focus-kept", "true");
        row.addEventListener("blur", () => row.removeAttribute("data-focus-kept"), { once: true });
        // No timer: the ring stays while the row has focus, and goes with the next click or key.
        ringed = row;
        row.setAttribute("data-anchored", "true");
        document.addEventListener("pointerdown", unring, true);
        document.addEventListener("keydown", unring, true);
        row.addEventListener("blur", unring);
        finished = true;
        observer.disconnect();
      });
    };
    const observer = new MutationObserver(reveal);
    observer.observe(page, { childList: true, subtree: true, attributes: true, attributeFilter: ["hidden"] });
    reveal();
    return () => { observer.disconnect(); cancelAnimationFrame(frame); unring(); };
  }, [target, current]);

  // The section list scrolls on a short window, so the open section is kept in view.
  const searching = Boolean(query.trim());
  const totalSearchItems = results.length + sectionResults.length;
  const safeActiveSearchIndex = searching && totalSearchItems > 0 ? Math.min(activeSearchIndex, totalSearchItems - 1) : -1;
  const activeOptionId = safeActiveSearchIndex >= 0 ? `${searchMenuId}-opt-${safeActiveSearchIndex}` : undefined;
  const updateStripScroll = useCallback(() => {
    const strip = narrowStrip.current;
    if (!strip) {
      setStripCanScrollLeft(false);
      setStripCanScrollRight(false);
      return;
    }
    setStripCanScrollLeft(strip.scrollLeft > 2);
    setStripCanScrollRight(strip.scrollWidth - strip.clientWidth - strip.scrollLeft > 2);
  }, []);
  useEffect(() => {
    if (!searching || safeActiveSearchIndex < 0 || (narrow && !narrowSearchOpen)) return;
    const menu = ref.current?.querySelector<HTMLElement>(".settings-search-menu");
    if (!menu) return;
    const reveal = () => menu.querySelector<HTMLElement>('a[data-active="true"]')?.scrollIntoView?.({ block: "nearest" });
    reveal();
    // Zoom can resize the result list again after the shell switches layouts.
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(reveal);
    observer.observe(menu);
    return () => observer.disconnect();
  }, [searching, safeActiveSearchIndex, narrow, narrowSearchOpen]);
  useEffect(() => {
    if (narrow) {
      const strip = narrowStrip.current;
      strip?.querySelector<HTMLElement>('[aria-current="page"]')?.scrollIntoView?.({ inline: "nearest", block: "nearest" });
      updateStripScroll();
      return;
    }
    if (searching) return;
    const nav = ref.current?.querySelector<HTMLElement>(".settings-nav");
    nav?.querySelector<HTMLElement>('[aria-current="page"]')?.scrollIntoView?.({ block: "nearest" });
  }, [current, searching, narrow, updateStripScroll]);
  useEffect(() => {
    if (!narrow) {
      setStripCanScrollLeft(false);
      setStripCanScrollRight(false);
      return;
    }
    const strip = narrowStrip.current;
    if (!strip || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(updateStripScroll);
    observer.observe(strip);
    updateStripScroll();
    return () => observer.disconnect();
  }, [narrow, updateStripScroll]);

  useEffect(() => {
    const scroller = ref.current?.querySelector<HTMLElement>(".settings-scroll");
    if (scroller) scroller.scrollTop = 0;
  }, [current]);

  const optionProps = (index: number) => ({ id: `${searchMenuId}-opt-${index}`, role: "option" as const, "aria-selected": safeActiveSearchIndex === index, "data-active": safeActiveSearchIndex === index ? "true" : undefined, onPointerMove: () => setActiveSearchIndex(index) });

  const renderSearchBox = () => (
    <div className="settings-search-wrap" data-searching={searching ? "true" : undefined}>
      <div className="settings-search">
        <Search size={16} strokeWidth={1.5} aria-hidden />
        <input
          ref={searchInput} type="search" role="combobox" aria-label="Search settings" aria-expanded={searching}
          aria-autocomplete="list" aria-controls={searching ? searchMenuId : undefined} aria-activedescendant={activeOptionId}
          placeholder="Search settings" value={query}
          onFocus={() => { searchFocused.current = true; }}
          onBlur={(event) => {
            // A media query can hide the focused input before ResizeObserver switches layouts.
            if (event.relatedTarget || event.currentTarget.getClientRects().length) searchFocused.current = false;
          }}
          onChange={(event) => { setQuery(event.target.value); setActiveSearchIndex(0); }}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing) {
              // A search input would otherwise clear the query when dismissing an IME candidate.
              if (event.key === "Escape") event.preventDefault();
              return;
            }
            if (event.key === "ArrowDown" && searching && totalSearchItems > 0) { event.preventDefault(); setActiveSearchIndex((safeActiveSearchIndex + 1) % totalSearchItems); return; }
            if (event.key === "ArrowUp" && searching && totalSearchItems > 0) { event.preventDefault(); setActiveSearchIndex((safeActiveSearchIndex - 1 + totalSearchItems) % totalSearchItems); return; }
            if (event.key === "Escape") { event.preventDefault(); if (searching) { setQuery(""); setActiveSearchIndex(0); } else if (narrow && narrowSearchOpen) closeNarrowSearch(true); else onClose(); }
            if (event.key === "Enter") {
              (ref.current?.querySelector<HTMLElement>('.settings-search-menu a[data-active="true"]') ?? ref.current?.querySelector<HTMLElement>(".settings-search-menu a"))?.click();
            }
          }}
        />
        {query ? <button type="button" className="settings-clear-search" aria-label="Clear search" title="Clear search"
          onClick={() => { setQuery(""); setActiveSearchIndex(0); searchInput.current?.focus(); }}><X size={14} strokeWidth={1.5} aria-hidden /></button> : null}
      </div>
      {searching ? (
        <div id={searchMenuId} className="settings-search-menu" role="listbox" aria-label="Search results">
          {totalSearchItems ? <>
            {results.length ? <p className="mh" role="presentation">Settings</p> : null}
            {results.map((item, index) => (
              <a {...optionProps(index)} className="settings-search-result" key={item.id}
                aria-label={`${item.title} · ${labels[item.section]}`} aria-description={groupOf.get(item.section)}
                href={routeHref(sectionRoute(item.section, item.id))}
                onClick={(event) => {
                  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                  event.preventDefault();
                  setQuery(""); setActiveSearchIndex(0); setTarget({ id: item.id });
                  if (narrow) setNarrowSearchOpen(false);
                  navigate(sectionRoute(item.section, item.id));
                }}>
                <span>{item.title}</span><small>{groupOf.get(item.section)} › {labels[item.section]}</small><ChevronRight size={14} aria-hidden />
              </a>
            ))}
            {sectionResults.length ? <p className="mh" role="presentation">Sections</p> : null}
            {sectionResults.map((section, index) => (
              <a {...optionProps(results.length + index)} key={section}
                aria-label={labels[section]} aria-description={groupOf.get(section)} href={routeHref(sectionRoute(section))}
                onClick={() => { setQuery(""); setActiveSearchIndex(0); setTarget(null); if (narrow) setNarrowSearchOpen(false); }}>
                <span>{labels[section]}</span><small>{groupOf.get(section)}</small><ChevronRight size={14} aria-hidden />
              </a>
            ))}
          </> : (
            <div className="settings-search-empty" role="status">
              <p>No settings found</p>
              <small>Press {isMacClient() ? "⌘K" : "Ctrl+K"} to jump to Skills, Memory, Usage, Archive, or Plugins.</small>
            </div>
          )}
        </div>
      ) : null}
    </div>
  );

  return (
    <section
      ref={setRef}
      className="settings-page"
      data-sidebar-collapsed={collapsed ? "true" : undefined}
      role="region"
      aria-label="Settings"
    >
      <aside className="settings-side" aria-label="Settings navigation"
        hidden={narrow || undefined} aria-hidden={narrow ? true : undefined} inert={narrow}>
        <NativeButton className="preferences-back" size="sm" variant="ghost" onClick={onClose}
          icon={<ArrowLeft size={15} strokeWidth={1.5} aria-hidden />}>Return to workspace</NativeButton>
        {!narrow ? renderSearchBox() : null}
        {!searching ? (
          <nav
            id={navId}
            className="settings-nav"
            aria-label="Settings sections"
            onFocus={(event) => {
              if (event.target instanceof HTMLElement) event.target.scrollIntoView?.({ block: "nearest" });
            }}
          >
            <SettingsPanelList current={current} labelOf={(entry) => labels[entry]}
              hrefOf={(entry) => routeHref(sectionRoute(entry))}
              onOpen={(entry) => {
                setQuery("");
                setTarget(null);
                window.dispatchEvent(new CustomEvent("orbyn:settings-section-reset", { detail: entry }));
              }} />
          </nav>
        ) : null}
      </aside>
      {!collapsed && !narrow ? <SidebarRail /> : null}
      <div className="settings-main">
        {narrow ? (
          <div className="settings-narrow-header">
            <div className="settings-narrow-strip-bar">
              <button
                type="button"
                className="settings-narrow-back"
                aria-label="Return to workspace"
                title="Return to workspace"
                onClick={onClose}
              >
                <ArrowLeft size={16} strokeWidth={1.5} aria-hidden />
              </button>
              <nav
                ref={narrowStrip}
                className="settings-nav-strip"
                aria-label="Settings sections"
                data-scroll-left={stripCanScrollLeft ? "true" : undefined}
                data-scroll-right={stripCanScrollRight ? "true" : undefined}
                onScroll={updateStripScroll}
                onFocus={(event) => {
                  if (event.target instanceof HTMLElement) {
                    event.target.scrollIntoView?.({ inline: "nearest", block: "nearest" });
                  }
                }}
              >
                <SettingsPanelList current={current} labelOf={(entry) => labels[entry]}
                  hrefOf={(entry) => routeHref(sectionRoute(entry))}
                  onOpen={(entry) => {
                    setQuery("");
                    setTarget(null);
                    setNarrowSearchOpen(false);
                    window.dispatchEvent(new CustomEvent("orbyn:settings-section-reset", { detail: entry }));
                  }} />
              </nav>
              <button
                ref={narrowSearchBtn}
                type="button"
                className="settings-narrow-search-btn"
                aria-label={narrowSearchOpen ? "Close settings search" : "Search settings"}
                title={narrowSearchOpen ? "Close settings search" : "Search settings"}
                aria-expanded={narrowSearchOpen}
                aria-controls={narrowSearchOpen ? narrowSearchId : undefined}
                onClick={() => {
                  if (narrowSearchOpen) {
                    closeNarrowSearch(false);
                  } else {
                    focusSearch.current = true;
                    setNarrowSearchOpen(true);
                  }
                }}
              >
                {narrowSearchOpen ? (
                  <><X size={14} strokeWidth={1.5} aria-hidden /><span>Close</span></>
                ) : (
                  <><Search size={14} strokeWidth={1.5} aria-hidden /><span>Search settings</span></>
                )}
              </button>
            </div>
            {narrowSearchOpen ? (
              <div id={narrowSearchId} className="settings-narrow-search-panel">
                {renderSearchBox()}
              </div>
            ) : null}
          </div>
        ) : null}
        {/* The page owns the only h1; its sections start at h2. */}
        <header className="settings-head">
          <h1 ref={titleRef} className="settings-title" tabIndex={-1} data-page-title>{labels[current]}</h1>
        </header>
        <div className="settings-scroll">
          <div className="settings-body">
            {note && dismissed !== note.key ? (
              <div className="settings-note" role="status">
                <span>{note.text}</span>
                <NativeButton size="sm" onClick={(event) => {
                  pendingNoteDismissFocus.current = event.currentTarget.contains(document.activeElement);
                  setDismissed(note.key);
                }}>Dismiss</NativeButton>
              </div>
            ) : null}
            {SCOPE_LINE_SECTIONS.has(current) ? <ScopeSentence /> : null}
            <SettingRowIds.Provider value={(title) => settingSearchId(current, title)}>
              <SettingsPanelBoundary key={current} section={current}>
                <View />
              </SettingsPanelBoundary>
            </SettingRowIds.Provider>
          </div>
        </div>
      </div>
    </section>
  );
}
