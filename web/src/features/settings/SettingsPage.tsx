import { SCOPE_LINE_SECTIONS, SettingsScopeProvider } from "./rows/SettingsScopeContext";
import { ScopeSentence } from "./rows/ScopeSentence";
import { SettingGroup, SettingRow, SettingRowIds } from "./rows/SettingRow";
import { settingsLink } from "./settingsLink";
import { SETTINGS, searchSettings, settingSearchId } from "./settingsSearch";
import { api } from "./api";
import { onShellChange } from "./api";
import { useAsync } from "../../lib/useAsync";
import { navigate, useRoute } from "../../product/state/route";
import { ArrowLeft, ArrowUpRight, ChevronRight, Folder, Info, MessageSquare, Plug, Search, SlidersHorizontal, User, Users, X, type LucideIcon } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useNarrowPage } from "./useNarrowPage";
import { SettingsCrumbs } from "./SettingsCrumbs";
import { SettingsSubPageContext, SUBPAGES } from "./subPage";
import { routeHref, type SettingsSection, type SettingsSubPage } from "../../product/state/route";
import { LinkButton } from "../../ui/controls";
import { NativeButton } from "../../ui/native";
import { AppearanceSection } from "./pages/Appearance";
import { KeybindingsSection } from "./pages/Keybindings";
import { AccountSection, useAccountGate } from "../account";
import { CrewSettingsSection, useCrewFlag } from "../crew";
import { BrowserProfilesSection } from "./browser/BrowserProfiles";
import { MaintenanceSection } from "./maintenance/Maintenance";
import { ProjectsSection } from "./projects/Projects";
import { ProvidersSection } from "./providers/Providers";
import { AboutSection } from "./sections/AboutSection";
import { ChatSection } from "./sections/ChatSection";
import { DiffsSection } from "./sections/DiffsSection";
import { GeneralSection } from "./sections/GeneralSection";
import { LabsSection } from "./sections/LabsSection";
import { SourceControlSection } from "./sections/SourceControlSection";
import { WorktreesSection } from "./sections/WorktreesSection";
import { SecretsSection } from "./secrets/SecretsSection";
import { ScheduledTaskDefaults } from "./scheduled-tasks/ScheduledTasks";
import { ThreadsSection } from "./pages/Threads";
import { ToolsConnectorsSection } from "./tools-connectors/ToolsConnectors";
import { ConnectionsSection } from "./connections/ConnectionsSection";

export const labels: Record<SettingsSection, string> = {
  general: "General",
  account: "Account",
  connections: "Connections",
  appearance: "Appearance",
  chat: "Chat",
  diffs: "Diffs & pull requests",
  keybindings: "Keybindings",
  providers: "Providers",
  tools: "Tools and connectors",
  threads: "Threads",
  tasks: "Schedule defaults",
  projects: "Projects",
  "source-control": "Source control",
  worktrees: "Worktrees",
  browser: "Browser",
  crew: "Crew",
  secrets: "Secrets",
  maintenance: "Maintenance",
  labs: "Labs",
  about: "About",
  archive: "Archive",
};

type Group = { label: string; icon: LucideIcon; sections: SettingsSection[] };
const groups: Group[] = [
  { label: "General", icon: SlidersHorizontal, sections: ["general", "appearance", "keybindings", "about"] },
  { label: "Chat & Code", icon: MessageSquare, sections: ["chat", "threads", "diffs"] },
  { label: "Projects", icon: Folder, sections: ["projects", "source-control", "worktrees"] },
  { label: "Crew & automation", icon: Users, sections: ["crew", "tasks"] },
  { label: "Connections & access", icon: Plug, sections: ["providers", "connections", "tools", "browser", "secrets"] },
  { label: "Account & usage", icon: User, sections: ["account", "maintenance", "labs"] },
];

const destinations = [
  { name: "skills", label: "Skills", group: "Projects", keywords: "library commands" },
  { name: "memory", label: "Memory", group: "Projects", keywords: "notes saved context" },
  { name: "usage", label: "Usage", group: "Account & usage", keywords: "limits quota costs" },
  { name: "tasks", label: "Scheduled tasks", group: "Crew & automation", keywords: "schedule work tasks jobs" },
  { name: "archive", label: "Archive", group: "Chat & Code", keywords: "history restore archived conversations" },
  { name: "plugins", label: "Plugins", group: "Connections & access", keywords: "voice computer use snap shot mcp connectors beta" },
] as const;

const groupOf = new Map(groups.flatMap(({ label, sections }) => sections.map((section) => [section, label] as const)));
const aliases: Partial<Record<SettingsSection, readonly string[]>> = {
  diffs: ["pr", "prs"], keybindings: ["shortcut", "shortcuts", "keyboard shortcuts"], crew: ["bot", "bots", "agent", "agents"],
};

const views: Record<SettingsSection, () => React.JSX.Element | null> = {
  general: GeneralSection,
  account: AccountSection,
  connections: ConnectionsSection,
  appearance: AppearanceSection,
  chat: ChatSection,
  diffs: DiffsSection,
  tasks: ScheduledTaskDefaults,
  "source-control": SourceControlSection,
  worktrees: WorktreesSection,
  browser: BrowserProfilesSection,
  crew: CrewSettingsSection,
  secrets: SecretsSection,
  labs: LabsSection,
  about: AboutSection,
  archive: () => (
    <SettingGroup>
      <SettingRow
        title="Archived chats"
        description="View, restore, or permanently delete archived conversations."
      >
        <LinkButton href={routeHref({ name: "archive" })}>Open archive</LinkButton>
      </SettingRow>
    </SettingGroup>
  ),
  keybindings: KeybindingsSection,
  providers: ProvidersSection,
  tools: ToolsConnectorsSection,
  threads: ThreadsSection,
  projects: ProjectsSection,
  maintenance: MaintenanceSection,
};

/** Settings fill the main area of the frame: a section list on the left, the open section on the right. */
export function SettingsPage({ section, sub = null, unknown, row, onClose }: { section: SettingsSection | null; sub?: SettingsSubPage | null; unknown?: string; row?: string; onClose(): void }) {
  return <SettingsScopeProvider section={section ?? "general"}><SettingsPageContent section={section} sub={sub} unknown={unknown} row={row} onClose={onClose} /></SettingsScopeProvider>;
}

/** The rows an address can name: `chat/search-engine` is the row `chat-search-engine`. A Map, so a key such as `constructor` finds nothing. */
const ADDRESS_ROWS = new Map<string, string>(SETTINGS.flatMap((item) => (item.id.startsWith(`${item.section}-`) ? [[`${item.section}/${item.id.slice(item.section.length + 1)}`, item.id] as [string, string]] : [])));

/** A page name from an address, as the note shows it: plain text, shortened. */
const shown = (name: string) => (name.length > 40 ? `${name.slice(0, 40)}…` : name);

function SettingsPageContent({ section, sub, unknown, row: addressRow, onClose }: { section: SettingsSection | null; sub: SettingsSubPage | null; unknown?: string; row?: string; onClose(): void }) {
  const route = useRoute();
  const sectionRoute = (next: SettingsSection, id?: string) => settingsLink(route, next, id);
  const ref = useRef<HTMLElement | null>(null);
  const [measure, narrow] = useNarrowPage();
  const setRef = useCallback((element: HTMLElement | null) => { ref.current = element; return measure(element); }, [measure]);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const searchInput = useRef<HTMLInputElement>(null);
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
  const selectedGroup = groupOf.get(current) ?? "General";
  // Neither flag is off until its read has answered, so the note waits for that answer rather than flashing a page that is on.
  const offKnown = section === "crew" ? crewOffKnown : section === "account" ? accountOffKnown : false;
  const unavailableRow = !off && section && addressRow && !ADDRESS_ROWS.has(`${section}/${addressRow}`);
  const unavailableCrew = !off && section === "crew" && route.name === "settings" && route.unknownCrewPage;
  const note = unknown !== undefined
    ? { key: `unknown:${unknown}`, text: `There is no setting called “${shown(unknown)}” in this app. Showing General instead.` }
    : unavailableRow ? { key: `row:${section}:${addressRow}`, text: `This setting is unavailable. Showing ${labels[section]} instead.` }
    : unavailableCrew ? { key: "crew-page", text: "This Crew page is unavailable. Showing its parent page instead." }
    : off && section && offKnown ? { key: `off:${section}`, text: `That page is off on this device: “${shown(labels[section])}”. Showing General instead.` } : null;
  const View = views[current];
  // A sub-page belongs to its own page only.
  const open = sub && SUBPAGES[sub].parent === current ? sub : null;
  // Escape closes settings from anywhere, unless a dialog, menu or field is handling its own.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.defaultPrevented) return;
      if (event.key.toLowerCase() === "f" && (event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey &&
        !document.querySelector('dialog[open], [role="dialog"]')) {
        event.preventDefault();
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
      onClose();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [onClose]);

  const term = query.normalize("NFKC").trim().toLocaleLowerCase();
  const visible = (entry: SettingsSection) => (entry !== "account" || accountOn) && (entry !== "crew" || crewOn);
  const activeSections = groups.find(group => group.label === selectedGroup)?.sections.filter(visible) ?? [];
  const related = destinations.filter(item => item.group === selectedGroup);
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

  // The section list scrolls (down on a short window, sideways on a narrow one), so the open section is kept in view.
  const searching = Boolean(query.trim());
  useEffect(() => {
    if (searching) return;
    const scrollActive = () => {
      const nav = ref.current?.querySelector<HTMLElement>(".settings-nav");
      const active = nav?.querySelector<HTMLElement>('[aria-current="page"]');
      if (!nav || !active) return;
      active.scrollIntoView?.({ block: "nearest", inline: narrow ? "center" : "nearest" });
      if (narrow && nav.scrollWidth > nav.clientWidth) {
        const navBox = nav.getBoundingClientRect();
        const activeBox = active.getBoundingClientRect();
        const targetLeft = nav.scrollLeft + (activeBox.left - navBox.left) + activeBox.width / 2 - nav.clientWidth / 2;
        nav.scrollLeft = Math.max(0, Math.min(targetLeft, nav.scrollWidth - nav.clientWidth));
      }
    };
    scrollActive();
    if (!narrow) return;
    const frame = requestAnimationFrame(scrollActive);
    return () => cancelAnimationFrame(frame);
  }, [current, searching, narrow, accountOn, crewOn]);

  useEffect(() => {
    const scroller = ref.current?.querySelector<HTMLElement>(".settings-scroll");
    if (scroller) scroller.scrollTop = 0;
    ref.current?.querySelector<HTMLElement>('.preferences-details [aria-current="page"]')
      ?.scrollIntoView?.({ inline: "nearest", block: "nearest" });
  }, [current, open]);

  return (
    <section
      ref={setRef}
      className="settings-page"
      role="region"
      aria-label="Settings"
    >
      <div className="settings-side">
        <NativeButton className="preferences-back" size="sm" variant="ghost" onClick={onClose}
          icon={<ArrowLeft size={15} aria-hidden />}>Back</NativeButton>
        <div className="settings-search">
          <Search size={14} strokeWidth={1.5} aria-hidden />
          <input
            ref={searchInput}
            type="search"
            aria-label="Search settings"
            placeholder="Search settings"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault();
                if (searching) setQuery("");
                else onClose();
              }
              if (event.key === "Enter" && !event.nativeEvent.isComposing) ref.current?.querySelector<HTMLElement>(".settings-search-menu a")?.click();
            }}
          />
          {query ? <button type="button" className="settings-clear-search" aria-label="Clear search" title="Clear search"
            onClick={() => { setQuery(""); searchInput.current?.focus(); }}><X size={14} strokeWidth={1.5} aria-hidden /></button> : null}
        </div>
        {searching ? (
          <div className="settings-search-menu" aria-label="Search results">
            {results.length || sectionResults.length || destinationResults.length ? <>
              {results.length ? <p className="mh">Settings</p> : null}
              {results.map((item) => (
                <a className="settings-search-result" key={item.id} aria-label={`${item.title} · ${labels[item.section]}`} href={routeHref(sectionRoute(item.section, item.id))}
                  aria-description={groupOf.get(item.section)}
                  onClick={(event) => {
                    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                    event.preventDefault();
                    setQuery("");
                    setTarget({ id: item.id });
                    navigate(sectionRoute(item.section, item.id));
                  }}>
                  <span>{item.title}</span><small>{groupOf.get(item.section)} › {labels[item.section]}</small>
                  <ChevronRight size={14} aria-hidden />
                </a>
              ))}
              {sectionResults.length ? <p className="mh">Sections</p> : null}
              {sectionResults.map((section) => <a key={section} aria-label={labels[section]} aria-description={groupOf.get(section)}
                onClick={() => { setQuery(""); setTarget(null); }} href={routeHref(sectionRoute(section))}>
                <span>{labels[section]}</span><small>{groupOf.get(section)}</small>
                <ChevronRight size={14} aria-hidden />
              </a>)}
              {destinationResults.length ? <p className="mh">Open</p> : null}
              {destinationResults.map(item => <a key={item.name} href={routeHref({ name: item.name })}
                aria-label={item.label} onClick={() => setQuery("")}>
                <span>{item.label}</span><small>{item.group}</small><ArrowUpRight size={14} aria-hidden />
              </a>)}
            </> : <p role="status">No settings found</p>}
          </div>
        ) : null}
        <nav
          className="settings-nav"
          aria-label="Settings sections"
          onFocus={(event) => {
            // The browser's focus scroll moves the row part-way, centring the chip it reveals, and can stop short of
            // the end, so at a phone width the last chip stays clipped under the edge. Reveal the chip the keyboard reached.
            if (event.target instanceof HTMLElement) event.target.scrollIntoView?.({ block: "nearest", inline: "nearest" });
          }}
        >
          {groups.map(group => {
            const entry = group.sections.find(visible);
            if (!entry) return null;
            const Icon = group.icon;
            return <a key={group.label} href={routeHref(sectionRoute(entry))}
              onClick={() => { setQuery(""); setTarget(null); }}
              aria-current={group.label === selectedGroup ? "page" : undefined}>
              <Icon size={16} strokeWidth={1.6} aria-hidden />{group.label}
            </a>;
          })}
        </nav>
      </div>
      <div className="settings-main">
        {/* The page owns the only h1; its sections start at h2. */}
        <h1 className="sr-only" tabIndex={-1} data-page-title>{open ? SUBPAGES[open].label : labels[current]}</h1>
        <SettingsCrumbs section={current} label={labels[current]} sub={open} narrow={narrow} labelOf={(entry) => labels[entry]} />
        <header className="settings-head">
          <span className="settings-title" aria-hidden>{open ? SUBPAGES[open].label : labels[current]}</span>
        </header>
        {!open && <nav className="preferences-details" aria-label="Settings pages">
          {activeSections.map(entry => <a key={entry} href={routeHref(sectionRoute(entry))}
            onClick={() => { setTarget(null); setQuery(""); }} aria-current={entry === current ? "page" : undefined}>
            {labels[entry] === selectedGroup ? "Overview" : labels[entry]}
          </a>)}
          {related.map(item => <a key={item.name} href={routeHref({ name: item.name })}>
            {item.label}<ArrowUpRight size={12} aria-hidden />
          </a>)}
        </nav>}
        <div className="settings-scroll">
          <div className="settings-body">
            {note && dismissed !== note.key ? (
              <div className="settings-note" role="status">
                <span>{note.text}</span>
                <NativeButton size="sm" onClick={() => setDismissed(note.key)}>Dismiss</NativeButton>
              </div>
            ) : null}
            {SCOPE_LINE_SECTIONS.has(current) ? <ScopeSentence /> : null}
            {current === "general" ? <p className="settings-scope"><Info size={13} aria-hidden />{shell.data?.attached ? "Desktop app · applies to this computer" : "Applies to this computer"}</p> : null}
            {current === "maintenance" ? <p className="settings-scope"><Info size={13} aria-hidden />Applies to this computer</p> : null}
            <SettingRowIds.Provider value={(title) => settingSearchId(current, title)}>
              <SettingsSubPageContext.Provider value={open}><View key={current} /></SettingsSubPageContext.Provider>
            </SettingRowIds.Provider>
          </div>
        </div>
      </div>
    </section>
  );
}
