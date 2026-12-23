import { SCOPE_LINE_SECTIONS, SettingsScopeProvider } from "./rows/SettingsScopeContext";
import { ScopeSentence } from "./rows/ScopeSentence";
import { SettingRowIds } from "./rows/SettingRow";
import { settingsLink } from "./settingsLink";
import { SETTINGS, searchSettings, settingSearchId } from "./settingsSearch";
import { api } from "./api";
import { onShellChange } from "./api";
import { useAsync } from "../../lib/useAsync";
import { navigate, redirect, routeHref, useRoute, type SettingsSection, type SettingsSubPage } from "../../product/state/route";
import { ArrowLeft, ArrowUpRight, ChevronRight, PanelLeft, Search, X } from "lucide-react";
import { Component, useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { useNarrowPage } from "./useNarrowPage";
import { SettingsCrumbs } from "./SettingsCrumbs";
import { SettingsPanelList } from "./nav/SettingsPanelList";
import { destinations, groups } from "./nav/settingsGroups";
import { SettingsSubPageContext, SUBPAGES } from "./subPage";
import { SidebarRail } from "../../product/shell/SidebarRail";
import { useUi } from "../../product/state/ui";
import { NativeButton } from "../../ui/native";
import { useAccountGate } from "../account";
import { useCrewFlag } from "../crew";
import { resolveSettingsSectionPanel } from "./registry/settingsPanelRegistry";

export const labels: Record<SettingsSection, string> = {
  general: "General",
  account: "Account & Sync",
  appearance: "Appearance",
  chat: "Chat & Threads",
  keybindings: "Keybindings",
  providers: "Providers & Models",
  projects: "Projects",
  "source-control": "Git & Pull Requests",
  crew: "Crew",
  secrets: "Privacy & Redaction",
  maintenance: "System & About",
};

const groupOf = new Map(groups.flatMap(({ label, sections }) => sections.map((section) => [section, label] as const)));
const aliases: Partial<Record<SettingsSection, readonly string[]>> = {
  "source-control": ["pr", "prs", "git", "diff", "diffs", "worktree", "worktrees", "source control"],
  keybindings: ["shortcut", "shortcuts", "keyboard shortcuts"],
  providers: ["providers", "models", "engines", "ai", "warm next turn", "warm the next turn", "prewarm"],
  crew: ["bot", "bots", "agent", "agents"],
  secrets: ["secrets", "secret", "redaction", "masking", "privacy"],
  account: ["account", "sync", "sign in", "login"],
  maintenance: ["about", "maintenance", "system", "updates", "version", "licences", "licenses"],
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

/** Settings fill the main area of the frame: every page under its group heading on the left, the open page on the right. */
export function SettingsPage({ section, sub = null, unknown, row, onClose }: { section: SettingsSection | null; sub?: SettingsSubPage | null; unknown?: string; row?: string; onClose(): void }) {
  return <SettingsScopeProvider section={section ?? "general"}><SettingsPageContent section={section} sub={sub} unknown={unknown} row={row} onClose={onClose} /></SettingsScopeProvider>;
}

/** The rows an address can name: `chat/word-wrap` is the row `chat-word-wrap`. A Map, so a key such as `constructor` finds nothing. */
const ADDRESS_ROWS = new Map<string, string>(SETTINGS.flatMap((item) => (item.id.startsWith(`${item.section}-`) ? [[`${item.section}/${item.id.slice(item.section.length + 1)}`, item.id] as [string, string]] : [])));

/** A page name from an address, as the note shows it: plain text, shortened. */
const shown = (name: string) => (name.length > 40 ? `${name.slice(0, 40)}…` : name);

function SettingsPageContent({ section, sub, unknown, row: addressRow, onClose }: { section: SettingsSection | null; sub: SettingsSubPage | null; unknown?: string; row?: string; onClose(): void }) {
  const route = useRoute();
  useEffect(() => {
    if (route.name === "settings" && /^#\/settings\/(?:about(?:\/|\?|$)|connections(?:\/|\?|$)|diffs(?:\/|\?|$)|worktrees(?:\/|\?|$)|threads(?:\/|\?|$)|chat\/(?:while-a-turn-runs-enter|warm-next-turn)(?:\/|\?|$)|general\/poll-pull-requests(?:\/|\?|$)|appearance\/(?:default-theme|environment-icon)(?:\/|\?|$)|labs\/(?:multiline-rows|context-window-indicator)(?:\/|\?|$))/.test(window.location.hash)) {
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
  const [navOpen, setNavOpen] = useState(false);
  const searchInput = useRef<HTMLInputElement>(null);
  const navToggle = useRef<HTMLButtonElement>(null);
  const drawer = useRef<HTMLElement>(null);
  const focusSearch = useRef(false);
  const restoreFocus = useRef(false);
  const navId = useId();
  const searchMenuId = useId();
  const [target, setTarget] = useState<{ id: string; anchor?: boolean } | null>(null);
  const shell = useAsync("settings-search-shell", (signal, how) => api.shell(signal, how.force), { keep: true });
  // A row that exists only on macOS is left out of search elsewhere, so a result never lands on a missing row.
  const info = useAsync("environment-identity", (signal) => api.info(signal));
  // The Account category exists only while the sign-in gate is on: no dead entry, nothing disabled-looking.
  const account = useAccountGate();
  const accountOn = account.on;
  // The Account branch's own read answers `available`. Its flag is false until that read answers, so before the answer
  // that false is not yet a fact and the note waits: a gate that is on would flash an off Account. The same read settles
  // it; what is drawn stays the flag's to decide. A failed read stays unknown, so it draws no note either.
  const accountOffKnown = account.known && !accountOn;
  // Crew is Preview: its category exists only while the service says Crew is on.
  const crewOn = useCrewFlag();
  // This page reads the same connection info the Crew flag comes from. The flag is false until the app's start-time read
  // answers; before this read answers too, that false is not yet a fact, so the note waits: a Crew that is on would flash it.
  // Once this read answers it settles the note; what is drawn stays the flag's to decide.
  const crewOffKnown = info.status === "ready" && info.data.crew_preview !== true;
  // A page that is off on this device opens General with a note that says so (a page that does not exist has its own note).
  const off = (section === "account" && !accountOn) || (section === "crew" && !crewOn);
  const current = off ? "general" : (section ?? "general");
  // Neither flag is off until its read has answered, so the note waits for that answer rather than flashing a page that is on.
  const offKnown = section === "crew" ? crewOffKnown : section === "account" ? accountOffKnown : false;
  const unavailableRow = !off && section && addressRow && !ADDRESS_ROWS.has(`${section}/${addressRow}`);
  const unavailableCrew = !off && section === "crew" && route.name === "settings" && route.unknownCrewPage;
  const note = unknown !== undefined
    ? { key: `unknown:${unknown}`, text: `There is no setting called “${shown(unknown)}” in this app. Showing General instead.` }
    : unavailableRow ? { key: `row:${section}:${addressRow}`, text: `This setting is unavailable. Showing ${labels[section]} instead.` }
    : unavailableCrew ? { key: "crew-page", text: "This Crew page is unavailable. Showing its parent page instead." }
    : off && section && offKnown ? { key: `off:${section}`, text: `That page is off on this device: “${shown(labels[section])}”. Showing General instead.` } : null;
  const { Component: View } = resolveSettingsSectionPanel(current);
  // A sub-page belongs to its own page only.
  const open = sub && SUBPAGES[sub].parent === current ? sub : null;
  const closeNav = useCallback((returnFocus = false) => {
    restoreFocus.current = returnFocus;
    setNavOpen(false);
  }, []);
  // The narrow drawer is a transient overlay: it closes on navigation, when the window widens, and gives focus back.
  useEffect(() => {
    if (!narrow) setNavOpen(false);
  }, [narrow]);
  useEffect(() => {
    setNavOpen(false);
  }, [current, open]);
  useEffect(() => {
    if (!narrow || navOpen) return;
    if (!restoreFocus.current) return;
    restoreFocus.current = false;
    navToggle.current?.focus();
  }, [narrow, navOpen]);
  useEffect(() => {
    if (!narrow || !navOpen) return;
    if (focusSearch.current) {
      focusSearch.current = false;
      searchInput.current?.focus();
      searchInput.current?.select();
      return;
    }
    const active = drawer.current?.querySelector<HTMLElement>('.settings-nav [aria-current="page"]');
    (active ?? drawer.current?.querySelector<HTMLElement>("a[href], button, input"))?.focus();
  }, [narrow, navOpen]);
  // Escape closes settings from anywhere, unless a dialog, menu or field is handling its own.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.defaultPrevented) return;
      if (event.key.toLowerCase() === "f" && (event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey &&
        !document.querySelector('dialog[open], [role="dialog"]')) {
        event.preventDefault();
        if (narrow && !navOpen) {
          focusSearch.current = true;
          setNavOpen(true);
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
      if (narrow && navOpen) {
        closeNav(true);
        return;
      }
      onClose();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [onClose, narrow, navOpen, closeNav]);

  const term = query.normalize("NFKC").trim().toLocaleLowerCase();
  const visible = (entry: SettingsSection) => (entry !== "account" || accountOn) && (entry !== "crew" || crewOn);
  const destinationResults = destinations.filter(item =>
    [item.label, item.keywords].some(label => label.toLocaleLowerCase().includes(term)));
  const sectionResults = groups.flatMap((group) => group.sections).filter((entry) =>
    visible(entry) && (groupOf.get(entry)?.toLocaleLowerCase() === term || aliases[entry]?.includes(term) || (!/^prs?$/.test(term) && labels[entry].toLocaleLowerCase().includes(term))));
  // A shell-changed event reads past any read in flight: that answer may hold the older facts.
  const reloadShell = shell.reloadNow;
  useEffect(() => onShellChange(reloadShell), [reloadShell]);
  const results = useMemo(() => {
    const available = new Set<"cli" | "accessibility" | "screen_recording">();
    if (shell.data?.facts?.cli) available.add("cli");
    for (const permission of shell.data?.facts?.permissions ?? []) {
      if (permission.id === "accessibility" || permission.id === "screen_recording") available.add(permission.id);
    }
    return searchSettings(query, shell.data?.attached === true, available, info.data?.platform === "macos")
      .filter((item) => (item.section !== "account" || accountOn) && (item.section !== "crew" || crewOn));
  }, [query, shell.data, info.data, accountOn, crewOn]);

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
    const unring = () => {
      ringed?.removeAttribute("data-anchored");
      document.removeEventListener("pointerdown", unring, true);
      document.removeEventListener("keydown", unring, true);
      ringed?.removeEventListener("blur", unring);
      ringed = null;
    };
    const reveal = () => {
      if (finished) return;
      const row = page.querySelector<HTMLElement>(`[id="${target.id}"]`);
      if (!row) return;
      row.dispatchEvent(new Event("reveal-setting", { bubbles: true }));
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        if (row.closest("[hidden]")) return;
        row.scrollIntoView?.({ block: "center" });
        row.focus({ preventScroll: true });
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
  const totalSearchItems = results.length + sectionResults.length + destinationResults.length;
  const safeActiveSearchIndex = searching && totalSearchItems > 0 ? Math.min(activeSearchIndex, totalSearchItems - 1) : -1;
  const activeOptionId = safeActiveSearchIndex >= 0 ? `${searchMenuId}-opt-${safeActiveSearchIndex}` : undefined;
  useEffect(() => {
    if (!searching || safeActiveSearchIndex < 0) return;
    ref.current?.querySelector<HTMLElement>('.settings-search-menu a[data-active="true"]')?.scrollIntoView?.({ block: "nearest" });
  }, [searching, safeActiveSearchIndex]);
  useEffect(() => {
    if (searching || (narrow && !navOpen)) return;
    const nav = ref.current?.querySelector<HTMLElement>(".settings-nav");
    nav?.querySelector<HTMLElement>('[aria-current="page"]')?.scrollIntoView?.({ block: "nearest" });
  }, [current, searching, narrow, navOpen, accountOn, crewOn]);

  useEffect(() => {
    const scroller = ref.current?.querySelector<HTMLElement>(".settings-scroll");
    if (scroller) scroller.scrollTop = 0;
  }, [current, open]);

  return (
    <section
      ref={setRef}
      className="settings-page"
      data-sidebar-collapsed={collapsed ? "true" : undefined}
      data-nav-open={narrow && navOpen ? "true" : undefined}
      role="region"
      aria-label="Settings"
    >
      <aside ref={drawer} className="settings-side" aria-label="Settings navigation"
        aria-hidden={narrow && !navOpen ? true : undefined} inert={narrow && !navOpen}>
        <NativeButton className="preferences-back" size="sm" variant="ghost" onClick={onClose}
          icon={<ArrowLeft size={16} strokeWidth={1.5} aria-hidden />}>Return to workspace</NativeButton>
        <div className="settings-search">
          <Search size={16} strokeWidth={1.5} aria-hidden />
          <input
            ref={searchInput}
            type="search"
            role="combobox"
            aria-label="Search settings"
            aria-expanded={searching}
            aria-autocomplete="list"
            aria-controls={searching ? searchMenuId : undefined}
            aria-activedescendant={activeOptionId}
            placeholder="Search settings"
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
              setActiveSearchIndex(0);
            }}
            onKeyDown={(event) => {
              if (event.key === "ArrowDown" && searching && totalSearchItems > 0) {
                event.preventDefault();
                setActiveSearchIndex((safeActiveSearchIndex + 1) % totalSearchItems);
                return;
              }
              if (event.key === "ArrowUp" && searching && totalSearchItems > 0) {
                event.preventDefault();
                setActiveSearchIndex((safeActiveSearchIndex - 1 + totalSearchItems) % totalSearchItems);
                return;
              }
              if (event.key === "Escape") {
                event.preventDefault();
                if (searching) {
                  setQuery("");
                  setActiveSearchIndex(0);
                } else if (narrow && navOpen) closeNav(true);
                else onClose();
              }
              if (event.key === "Enter" && !event.nativeEvent.isComposing) {
                const active = ref.current?.querySelector<HTMLElement>('.settings-search-menu a[data-active="true"]')
                  ?? ref.current?.querySelector<HTMLElement>(".settings-search-menu a");
                active?.click();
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
                <a
                  id={`${searchMenuId}-opt-${index}`}
                  role="option"
                  aria-selected={safeActiveSearchIndex === index}
                  className="settings-search-result"
                  key={item.id}
                  data-active={safeActiveSearchIndex === index ? "true" : undefined}
                  aria-label={`${item.title} · ${labels[item.section]}`}
                  href={routeHref(sectionRoute(item.section, item.id))}
                  aria-description={groupOf.get(item.section)}
                  onPointerEnter={() => setActiveSearchIndex(index)}
                  onClick={(event) => {
                    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                    event.preventDefault();
                    setQuery("");
                    setActiveSearchIndex(0);
                    setTarget({ id: item.id });
                    if (narrow) closeNav();
                    navigate(sectionRoute(item.section, item.id));
                  }}>
                  <span>{item.title}</span><small>{groupOf.get(item.section)} › {labels[item.section]}</small>
                  <ChevronRight size={14} aria-hidden />
                </a>
              ))}
              {sectionResults.length ? <p className="mh" role="presentation">Sections</p> : null}
              {sectionResults.map((section, index) => {
                const flatIndex = results.length + index;
                return (
                  <a
                    id={`${searchMenuId}-opt-${flatIndex}`}
                    role="option"
                    aria-selected={safeActiveSearchIndex === flatIndex}
                    key={section}
                    data-active={safeActiveSearchIndex === flatIndex ? "true" : undefined}
                    aria-label={labels[section]}
                    aria-description={groupOf.get(section)}
                    onPointerEnter={() => setActiveSearchIndex(flatIndex)}
                    onClick={() => { setQuery(""); setActiveSearchIndex(0); setTarget(null); if (narrow) closeNav(); }}
                    href={routeHref(sectionRoute(section))}
                  >
                    <span>{labels[section]}</span><small>{groupOf.get(section)}</small>
                    <ChevronRight size={14} aria-hidden />
                  </a>
                );
              })}
              {destinationResults.length ? <p className="mh" role="presentation">Open</p> : null}
              {destinationResults.map((item, index) => {
                const flatIndex = results.length + sectionResults.length + index;
                return (
                  <a
                    id={`${searchMenuId}-opt-${flatIndex}`}
                    role="option"
                    aria-selected={safeActiveSearchIndex === flatIndex}
                    key={item.name}
                    data-active={safeActiveSearchIndex === flatIndex ? "true" : undefined}
                    href={routeHref({ name: item.name })}
                    aria-label={item.label}
                    onPointerEnter={() => setActiveSearchIndex(flatIndex)}
                    onClick={() => { setQuery(""); setActiveSearchIndex(0); if (narrow) closeNav(); }}
                  >
                    <span>{item.label}</span><small>{item.group}</small><ArrowUpRight size={14} aria-hidden />
                  </a>
                );
              })}
            </> : <p role="status">No settings found</p>}
          </div>
        ) : null}
        <nav
          id={navId}
          className="settings-nav"
          aria-label="Settings sections"
          onFocus={(event) => {
            if (event.target instanceof HTMLElement) event.target.scrollIntoView?.({ block: "nearest" });
          }}
        >
          <SettingsPanelList current={current} visible={visible} labelOf={(entry) => labels[entry]}
            hrefOf={(entry) => routeHref(sectionRoute(entry))}
            onOpen={() => { setQuery(""); setTarget(null); if (narrow) closeNav(); }} />
        </nav>
      </aside>
      {narrow && navOpen ? <div className="settings-scrim" aria-hidden="true" onClick={() => closeNav(true)} /> : null}
      {!collapsed && !narrow ? <SidebarRail /> : null}
      <div className="settings-main" inert={narrow && navOpen}>
        {narrow ? (
          <div className="settings-narrow-bar">
            <button ref={navToggle} type="button" className="settings-nav-toggle"
              aria-label="Open Settings navigation" title="Open Settings navigation"
              aria-expanded={navOpen} aria-controls={navId} onClick={() => setNavOpen(true)}>
              <PanelLeft size={16} strokeWidth={1.5} aria-hidden />
            </button>
            <strong>Settings · {open ? SUBPAGES[open].label : labels[current]}</strong>
          </div>
        ) : null}
        {/* The page owns the only h1; its sections start at h2. */}
        <h1 className="sr-only" tabIndex={-1} data-page-title>{open ? SUBPAGES[open].label : labels[current]}</h1>
        {open ? <SettingsCrumbs section={current} label={labels[current]} sub={open} narrow={narrow} labelOf={(entry) => labels[entry]} /> : null}
        <header className="settings-head">
          <span className="settings-title" aria-hidden>{open ? SUBPAGES[open].label : labels[current]}</span>
        </header>
        <div className="settings-scroll">
          <div className="settings-body">
            {note && dismissed !== note.key ? (
              <div className="settings-note" role="status">
                <span>{note.text}</span>
                <NativeButton size="sm" onClick={() => setDismissed(note.key)}>Dismiss</NativeButton>
              </div>
            ) : null}
            {SCOPE_LINE_SECTIONS.has(current) ? <ScopeSentence /> : null}
            <SettingRowIds.Provider value={(title) => settingSearchId(current, title)}>
              <SettingsSubPageContext.Provider value={open}>
                <SettingsPanelBoundary key={current} section={current}>
                  <View />
                </SettingsPanelBoundary>
              </SettingsSubPageContext.Provider>
            </SettingRowIds.Provider>
          </div>
        </div>
      </div>
    </section>
  );
}
