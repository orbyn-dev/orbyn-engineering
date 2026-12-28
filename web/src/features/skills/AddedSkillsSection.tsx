import { ChevronDown, ChevronRight } from "lucide-react";
import { useId, useState, useSyncExternalStore } from "react";
import { navigate, routeHref } from "../../product/state/route";
import { NativeButton, StatusPill } from "../../ui/native";
import { ADDED_GROUP_NOTE, PROPOSED_GROUP_NOTE, lessonsWord, skillText } from "../crew";
import type { AddedSkill, ProposedSkill } from "./crewSkills";

const NARROW_SKILLS_QUERY = "(max-width: 640px)";

function subscribeNarrow(notify: () => void): () => void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return () => undefined;
  const query = window.matchMedia(NARROW_SKILLS_QUERY);
  query.addEventListener("change", notify);
  return () => query.removeEventListener("change", notify);
}

function snapshotNarrow(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  return window.matchMedia(NARROW_SKILLS_QUERY).matches;
}

/** Matches the `<= 640 px` breakpoint where `Added from lessons` groups into a collapsible list. */
function useNarrowAddedGroup(): boolean {
  return useSyncExternalStore(subscribeNarrow, snapshotNarrow);
}

/** The proposals that wait for a decision, above the skills themselves (KC9, the design's Proposed group). */
export function ProposedGroup({ items }: { items: ProposedSkill[] }) {
  return (
    <div className="skills-group">
      <h5 className="skills-group-head">
        Proposed
        <StatusPill tone="idle" label={String(items.length)} className="skills-group-count" />
      </h5>
      <div className="skills-grid">
        {items.map(({ proposal, repo }) => {
          const text = skillText(proposal.text);
          const name = text.name ?? "Proposed skill";
          return (
            <div
              className="skills-card skills-card-static skills-card-proposed"
              key={proposal.id}
              role="region"
              aria-label={`Proposed skill ${name}`}
            >
              <span className="skills-row-main">
                <strong>{name}</strong>
                {text.description ? <span className="skills-description">{text.description}</span> : null}
                <span className="skills-source">{`From ${lessonsWord(proposal.lessons.length)} · Personal`}</span>
              </span>
              <span className="skills-foot">
                <StatusPill tone="working" label="Proposed" />
                <NativeButton
                  size="sm"
                  variant="primary"
                  className="skills-review"
                  aria-label={`Review: ${name}`}
                  onClick={() => navigate({ name: "settings", section: "crew", crewPage: "skill-proposal", repo: repo.id, id: proposal.id })}
                >
                  Review
                </NativeButton>
              </span>
            </div>
          );
        })}
      </div>
      <p className="skills-group-note">{PROPOSED_GROUP_NOTE}</p>
    </div>
  );
}

/**
 * The skills a person approved from Crew proposals: Personal, and above Built in (KC9, Added from lessons).
 * Expanded on wide desktop; grouped into an accessible collapsible list on narrow widths (<= 640 px).
 */
export function AddedGroup({ items, projectId }: { items: AddedSkill[]; projectId?: string }) {
  const narrow = useNarrowAddedGroup();
  const [expanded, setExpanded] = useState(false);
  const listId = useId();
  const showList = !narrow || expanded;

  return (
    <div className={narrow ? "skills-group skills-group-added skills-group-collapsible" : "skills-group skills-group-added"}>
      {narrow ? (
        <h5 className="skills-group-head">
          <button
            type="button"
            className="skills-group-toggle"
            aria-expanded={expanded}
            aria-controls={listId}
            onClick={() => setExpanded((open) => !open)}
          >
            {expanded ? <ChevronDown size={14} strokeWidth={1.5} aria-hidden /> : <ChevronRight size={14} strokeWidth={1.5} aria-hidden />}
            <span>Added from lessons</span>
            <StatusPill tone="idle" label={String(items.length)} className="skills-group-count" />
          </button>
        </h5>
      ) : (
        <h5 className="skills-group-head">
          Added from lessons
          <StatusPill tone="idle" label={String(items.length)} className="skills-group-count" />
        </h5>
      )}
      {showList ? (
        <div id={listId} className="skills-added-body">
          <p className="skills-group-note">{ADDED_GROUP_NOTE}</p>
          <div className="skills-grid">
            {items.map((skill) => (
              <div className="skills-card skills-card-static" key={`${skill.repo.id}:${skill.name}`}>
                <span className="skills-row-main">
                  <strong>
                    <a className="skills-added-link" href={routeHref({ name: "skills", projectId, skill: skill.name })}>
                      {skill.name}
                    </a>
                  </strong>
                  {skill.description ? <span className="skills-description">{skill.description}</span> : null}
                  <span className="skills-source">
                    {`From ${lessonsWord(skill.lessons)} in `}
                    <button
                      type="button"
                      onClick={() => navigate({ name: "settings", section: "crew", crewPage: "lessons", repo: skill.repo.id })}
                    >
                      {skill.repo.name}
                    </button>
                  </span>
                </span>
                <span className="skills-foot">
                  <StatusPill tone="idle" label="Personal" />
                </span>
              </div>
            ))}
          </div>
        </div>
      ) : null}
    </div>
  );
}
