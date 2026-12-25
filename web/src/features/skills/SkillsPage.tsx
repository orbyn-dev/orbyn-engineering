import { Book, Search, X } from "lucide-react";
import "../../styles/pages.css";
import { useEffect, useRef, useState } from "react";
import type { SkillSummary } from "../../generated/SkillSummary";
import { useWaited } from "../../lib/motion";
import { useLayoutWidth } from "../../lib/useLayout";
import { SkillDraftAction } from "./SkillDraftAction";
import { navigate, routeHref, useRoute } from "../../product/state/route";
import { useVisibleProjects } from "../../product/state/workspace";
import { NativeButton, SearchPill, StatusPill } from "../../ui/native";
import { ErrorState, NarrowBack } from "../../product/ui/states";
import { useSkills } from "./skillsStore";
import { useCrewSkills } from "./crewSkills";
import { AddedGroup, ProposedGroup } from "./AddedSkillsSection";
import { PersonalSkillView } from "./PersonalSkillView";
import { SkillsLibraryPanel } from "./library/SkillsLibrary";
import "./skills.css";

/**
 * The card that opened the page a person is on, and where the list stood when they pressed it, kept with
 * the history entry rather than in this page: the shell's screen boundary is keyed by the address, so a
 * skill's own address remounts the page, and a ref would forget the card the moment it was opened. Back
 * then landed on the page title instead of the card, and the list came back at its top.
 */
const OPENED_CARD = "orbynSkillsOpenedCard";
const LIST_SCROLL = "orbynSkillsListScroll";

interface ListMemory {
  /** The card that was pressed, or null when this entry was not reached by pressing one. */
  card: string | null;
  /** Where the list stood when that card was pressed. */
  scroll: number;
  search: string;
  category: string;
}

function listMemory(): ListMemory {
  const state: unknown = window.history.state;
  const held: Record<string, unknown> = typeof state === "object" && state !== null ? (state as Record<string, unknown>) : {};
  const card = held[OPENED_CARD];
  const scroll = held[LIST_SCROLL];
  const search = typeof held.skillsSearch === "string" ? held.skillsSearch : "";
  const category = typeof held.skillsCategory === "string" ? held.skillsCategory : "All";
  return { search, category, card: typeof card === "string" ? card : null, scroll: typeof scroll === "number" ? scroll : 0 };
}

/** Noted at the press, not when the page opens: going back may come before the page has drawn. */
function rememberOpened(card: string, scroll: number, skillsSearch: string, skillsCategory: string): void {
  const state: unknown = window.history.state;
  const held: Record<string, unknown> = typeof state === "object" && state !== null ? (state as Record<string, unknown>) : {};
  window.history.replaceState({ ...held, skillsSearch, skillsCategory, [OPENED_CARD]: card, [LIST_SCROLL]: scroll }, "");
}

/** The categories the library itself defines, in the order its catalog lists them. A skill with none shows only under All. */
export const categoriesOf = (skills: readonly SkillSummary[]): string[] => [
  ...new Set(skills.map((skill) => skill.category.trim()).filter((category) => category !== "")),
];

export function SkillsPage({ skill }: { skill?: string }) {
  const result = useSkills();
  // Crew's skill proposals and the skills approved from them (KC9): nothing is read while Crew Preview is off, and a
  // service without the routes answers 404, so the page then draws exactly what it drew before.
  const crew = useCrewSkills();
  const phone = useLayoutWidth() === "phone";
  const slow = useWaited(result.loading && !result.data);
  const route = useRoute();
  const projectId = route.name === "skills" ? route.projectId : undefined;
  const project = useVisibleProjects()?.find((item) => item.id === projectId);
  const heading = useRef<HTMLHeadingElement>(null);
  // Read once, from the entry this page starts on: the shell remounts the page when the address moves,
  // which is where the card that opened it is known again.
  const [opened] = useState(listMemory);
  const [category, setCategory] = useState(opened.category);
  const [search, setSearch] = useState(opened.search);
  const grid = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const entries = result.data?.skills;
  const personal = crew.status === "ready" ? crew.added.find((entry) => entry.name === skill) : undefined;
  const known = entries?.some((entry) => entry.name === skill) || personal !== undefined;
  // A skill added from lessons is known only once its read has answered with the list: while it runs, and when it failed,
  // the address is not known to be stale, so a bookmark to a personal skill is never rewritten on a failed read.
  const crewSettled = crew.status === "ready" || crew.status === "off";
  // A stale bookmark must not remain behind the catalog in the Back trail.
  useEffect(() => {
    if (!entries || skill === undefined || known || !crewSettled) return;
    window.history.replaceState(window.history.state, "", routeHref({ name: "skills", projectId }));
    window.dispatchEvent(new HashChangeEvent("hashchange"));
  }, [entries, skill, known, crewSettled, projectId]);
  // The shell moves focus into every new page after its own effects run, and prefers an element marked
  // data-autofocus: the card this entry remembers is marked, so the shell and this page agree on where focus
  // lands. Focus follows the route, once the library is there: into a skill's heading, or back to the card
  // that was pressed. It does not depend on the library's data itself: a later read of the same library
  // (a slow workspace read changes its revision) must not pull focus away from where the person is.
  const ready = entries !== undefined;
  useEffect(() => {
    if (!ready) return;
    if (skill !== undefined) {
      if (!known) return;
      heading.current?.focus();
      return;
    }
    const card = opened.card ? grid.current?.querySelector<HTMLElement>(`[data-skill="${CSS.escape(opened.card)}"]`) : null;
    (card ?? heading.current)?.focus({ preventScroll: true });
    if (opened.card && content.current) {
      const scroller = content.current;
      scroller.scrollTop = opened.scroll;
      if (card) {
        const bounds = scroller.getBoundingClientRect();
        const target = card.getBoundingClientRect();
        // Scroll offsets round to pixels, so round outward to keep the entire focused card visible.
        if (target.top < bounds.top) scroller.scrollTop += Math.floor(target.top - bounds.top);
        else if (target.bottom > bounds.bottom) scroller.scrollTop += Math.ceil(target.bottom - bounds.bottom);
      }
    }
  }, [skill, ready, known, opened]);

  // The phone has no persistent sidebar: keep a way out even while the catalog cannot load.
  if (phone && !result.data) {
    return <section className="skills-page" aria-label={skill === undefined ? "Skills" : "Skill"}>
      <header className="skills-heading">
        <NarrowBack to={skill === undefined ? undefined : { name: "skills", projectId }} />
        <h1 tabIndex={-1} data-page-title>{skill ?? "Skills"}</h1>
      </header>
      {result.error ? (
        <div className="skills-content">
          <ErrorState title="Couldn't load skills" failure={result.error} onRetry={() => void result.reload()} />
          {skill === undefined ? <SkillsLibraryPanel /> : null}
        </div>
      ) : slow ? <div className="skills-loading" role="status" aria-label="Loading skills">
          {Array.from({ length: 6 }, (_, index) => <div className="skills-placeholder" key={index} />)}
        </div> : null}
    </section>;
  }
  if (!result.data && !result.error) {
    return slow ? (
      <div className="skills-loading" role="status" aria-label="Loading skills">
        {Array.from({ length: 6 }, (_, index) => (
          <div className="skills-placeholder" key={index} />
        ))}
      </div>
    ) : null;
  }
  if (!result.data && result.error) {
    return (
      <section className="skills-page" aria-label={skill === undefined ? "Skills" : "Skill"}>
        <header className="skills-heading">
          <NarrowBack to={skill === undefined ? undefined : { name: "skills", projectId }} />
          <h1 tabIndex={-1} data-page-title>
            {skill ?? "Skills"}
          </h1>
        </header>
        <div className="skills-content">
          <ErrorState title="Couldn't load skills" failure={result.error} onRetry={() => void result.reload()} />
          {skill === undefined ? <SkillsLibraryPanel /> : null}
        </div>
      </section>
    );
  }
  if (!result.data || !entries) return null;
  const selected = skill === undefined ? undefined : entries.find((entry) => entry.name === skill);
  const query = search.trim().toLowerCase();
  const shown = entries.filter(
    (entry) => (category === "All" || entry.category.trim() === category) && (!query || `${entry.name} ${entry.description}`.toLowerCase().includes(query)),
  );
  const categories = categoriesOf(entries);
  // The Crew groups are drawn on the page a person lands on, as the design draws them: no filter and no search.
  const crewReady = crew.status === "ready";
  const showCrew = crewReady && category === "All" && query === "";
  const crewParts =
    crewReady && showCrew
      ? [
          crew.proposed.length > 0 ? `${crew.proposed.length} proposed` : "",
          crew.added.length > 0 ? `${crew.added.length} added from lessons` : "",
        ].filter(Boolean)
      : [];

  if (skill !== undefined) {
    if (!selected) {
      if (personal) return <PersonalSkillView skill={personal} heading={heading} projectId={projectId} />;
      // The address may name a skill added from lessons whose read has not answered yet: wait, do not draw a blank page.
      if (!crewSettled)
        return (
          <section className="skills-page" aria-label="Skill">
            <header className="skills-heading skills-heading-detail">
              <nav className="skills-crumbs" aria-label="Breadcrumb">
                <a
                  href={routeHref({ name: "skills", projectId })}
                  onClick={(event) => {
                    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                    event.preventDefault();
                    navigate({ name: "skills", projectId });
                  }}
                >
                  Skills
                </a>
                <span aria-hidden>/</span>
                <span aria-current="page">{skill}</span>
              </nav>
              <div className="skills-heading-row">
                <NarrowBack to={{ name: "skills", projectId }} />
                <h1 ref={heading} tabIndex={-1} data-page-title>
                  {skill}
                </h1>
              </div>
            </header>
            <div className="skills-loading" role="status" aria-label="Loading skills">
              <div className="skills-placeholder" />
            </div>
          </section>
        );
      return null;
    }
    const label = selected.category.trim();
    const backHref = routeHref({ name: "skills", projectId });
    return (
      <section className="skills-page" aria-label="Skill">
        <header className="skills-heading skills-heading-detail">
          <nav className="skills-crumbs" aria-label="Breadcrumb">
            <a
              href={backHref}
              onClick={(event) => {
                if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                event.preventDefault();
                navigate({ name: "skills", projectId });
              }}
            >
              Skills
            </a>
            <span aria-hidden>/</span>
            <span aria-current="page">{selected.name}</span>
          </nav>
          <div className="skills-heading-row">
            <NarrowBack to={{ name: "skills", projectId }} />
            <h1 ref={heading} tabIndex={-1} data-page-title>
              {selected.name}
            </h1>
            <span className="skills-subtitle">{label ? `Built in · ${label}` : "Built in"}</span>
            {selected.enabled ? <SkillDraftAction name={selected.name} projectId={projectId} /> : <span className="skills-subtitle">Disabled</span>}
          </div>
        </header>
        <div className="skills-detail skills-detail-one">
          {selected.description ? <section>
            <h2>What it does</h2>
            <p>{selected.description}</p>
          </section> : null}
          <section>
            <h2>Source</h2>
            <p>Built-in library{result.data.version ? ` · ${result.data.version}` : ""}</p>
            {selected.enabled ? <p>Adds <code>${selected.name}</code> to your draft. Review the message before sending.</p> : null}
          </section>
        </div>
      </section>
    );
  }

  // No workspace, or a library with nothing in it: the header stays, with no count, no filters and no grid. The Crew groups
  // are not built-in skills, so they are still drawn above the line.
  if (entries.length === 0) {
    return (
      <section className="skills-page" aria-label="Skills">
        <header className="skills-heading">
          <NarrowBack />
          <h1 ref={heading} tabIndex={-1} data-page-title>
            Skills
          </h1>
          {crewParts.length > 0 ? <span className="skills-subtitle">{crewParts.join(" · ")}</span> : null}
        </header>
        <div className="skills-content">
          {crewReady && crew.proposed.length > 0 ? <ProposedGroup items={crew.proposed} /> : null}
          {crewReady && crew.added.length > 0 ? <AddedGroup projectId={projectId} items={crew.added} /> : null}
          <div className="skills-empty">
            <Book size={16} strokeWidth={1.5} aria-hidden />
            <p role="status">No skills in this workspace yet.</p>
          </div>
          <SkillsLibraryPanel />
        </div>
      </section>
    );
  }

  return (
    <section className="skills-page" aria-label="Skills">
      <header className="skills-heading">
        <NarrowBack />
        <h1 ref={heading} tabIndex={-1} data-page-title>
          Skills
        </h1>
        <span className="skills-subtitle">
          {shown.length === 0 ? `0 of ${entries.length}` : [`${entries.length} built in`, ...crewParts].join(" · ")}
        </span>
      </header>
      {projectId ? <p className="skills-destination">Draft destination · {project?.name ?? "Project unavailable"}</p> : null}
      <div className="skills-filters" role="group" aria-label="Filter skills">
        {categories.length > 0 ? (
          <div className="skills-chip-rail">
            {(["All", ...categories] as const).map((value) => (
              <button type="button" className="skills-filter" key={value} aria-pressed={category === value} onClick={() => setCategory(value)}>
                {value}
              </button>
            ))}
          </div>
        ) : null}
        <SearchPill
          className="skills-search"
          ariaLabel="Search skills"
          placeholder="Search skills"
          value={search}
          onChange={setSearch}
        />
      </div>
      <div className="skills-content" ref={content}>
        {showCrew && crew.proposed.length > 0 ? <ProposedGroup items={crew.proposed} /> : null}
        {showCrew && crew.added.length > 0 ? <AddedGroup projectId={projectId} items={crew.added} /> : null}
        {showCrew ? (
          <h5 className="skills-group-head">
            Built in
            <StatusPill tone="idle" label={String(entries.length)} className="skills-group-count" />
          </h5>
        ) : null}
        <div role="status">
          {shown.length === 0 ? (
            <div className="skills-empty">
              <Search size={16} strokeWidth={1.5} aria-hidden />
              {query ? (
                <>
                  <b>{`No skills match \u201c${search.trim()}\u201d${category === "All" ? "" : ` in ${category}`}`}</b>
                  <p>Try a skill name or a word from what it does.</p>
                  <NativeButton size="sm" variant="secondary" icon={<X size={14} strokeWidth={1.5} aria-hidden />} onClick={() => setSearch("")}>
                    Clear search
                  </NativeButton>
                </>
              ) : (
                <b>{`No skills in ${category}`}</b>
              )}
            </div>
          ) : null}
        </div>
        <div className="skills-grid" ref={grid}>
          {shown.map((entry) => (
            <button type="button" className="skills-card" key={entry.name} data-skill={entry.name} data-autofocus={entry.name === opened.card || undefined} onClick={() => {
                // The card rides with the history entry, so Back finds it again after the shell has
                // remounted the page; the list position rides with it, so the row is where it was.
                rememberOpened(entry.name, content.current?.scrollTop ?? 0, search, category);
                navigate({ name: "skills", projectId, skill: entry.name });
              }}>
              <span className="skills-row-main">
                <strong>{entry.name}</strong>
                <span className="skills-description">{entry.description}</span>
              </span>
              {entry.category.trim() ? (
                <span className="skills-foot">
                  <StatusPill tone="idle" label={entry.category.trim()} />
                </span>
              ) : null}
            </button>
          ))}
        </div>
        <SkillsLibraryPanel />
      </div>
    </section>
  );
}
