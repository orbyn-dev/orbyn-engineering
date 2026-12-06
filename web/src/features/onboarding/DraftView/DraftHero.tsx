import { ChevronDown } from "lucide-react";
import type { Project } from "../../../api/types";
import { SkillsNotice } from "../SkillsNotice";
import { SUGGESTIONS } from "./suggestions";

/** Hero heading, project picker trigger, skills notice, and starter prompt suggestions. */
export function DraftHero({
  project,
  pending,
  pickerOpen,
  prompt,
  naming,
  onOpenPicker,
  onScratch,
  onSuggestion,
}: {
  project: Project | null;
  pending: boolean;
  pickerOpen: boolean;
  prompt: string;
  naming: boolean;
  onOpenPicker: (rect: DOMRect) => void;
  onScratch: () => void;
  onSuggestion: (text: string) => void;
}) {
  return (
    <div className="hero">
      <h1 className="hero-title" tabIndex={-1} data-page-title>
        {project ? (
          <>
            What should we build in{" "}
            <button
              type="button"
              className="hero-project"
              aria-haspopup="listbox"
              aria-expanded={pickerOpen}
              onClick={(event) => onOpenPicker(event.currentTarget.getBoundingClientRect())}
            >
              {project.name}
              <ChevronDown size={14} aria-hidden />
            </button>
            ?
          </>
        ) : (
          "What should we work on?"
        )}
      </h1>
      <p className="hero-sub">
        {project ? (
          <button type="button" className="hero-link" onClick={onScratch}>
            or start without a project
          </button>
        ) : (
          <button
            type="button"
            className="hero-project"
            aria-haspopup="listbox"
            aria-expanded={pickerOpen}
            onClick={(event) => onOpenPicker(event.currentTarget.getBoundingClientRect())}
          >
            No project
            <ChevronDown size={14} aria-hidden />
          </button>
        )}
      </p>
      <SkillsNotice />
      {(project || pending) && !prompt && !naming ? (
        <div className="draft-suggestions" role="group" aria-label="Suggestions">
          {SUGGESTIONS.map(({ icon: Icon, label, text }) => (
            <button key={label} type="button" onClick={() => onSuggestion(text)}>
              <Icon size={14} aria-hidden />
              {label}
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}
