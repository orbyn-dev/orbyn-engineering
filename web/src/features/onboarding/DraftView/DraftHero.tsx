import { ChevronDown } from "lucide-react";
import type { Project } from "../../../api/types";
import { SkillsNotice } from "../SkillsNotice";
import { StarterPrompts } from "../../../product/ui/StarterPrompts";

/** Hero heading, project picker trigger, skills notice, and starter prompt suggestions. */
export function DraftHero({
  project,
  pending,
  pickerOpen,
  projectLocked,
  prompt,
  naming,
  onOpenPicker,
  onScratch,
  onSuggestion,
}: {
  project: Project | null;
  pending: boolean;
  pickerOpen: boolean;
  projectLocked?: boolean;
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
              disabled={projectLocked}
              className="hero-project"
              aria-haspopup="listbox"
              aria-expanded={pickerOpen}
              onClick={(event) => onOpenPicker(event.currentTarget.getBoundingClientRect())}
            >
              {project.name}
              <ChevronDown size={14} strokeWidth={1.5} aria-hidden />
            </button>
            ?
          </>
        ) : (
          "What should we work on?"
        )}
      </h1>
      <p className="hero-sub">
        {project ? (
          <button type="button" className="hero-link" disabled={projectLocked} onClick={onScratch}>
            or start without a project
          </button>
        ) : (
          <button
            type="button"
            disabled={projectLocked}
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
      {(project || pending) && !prompt && !naming ? <StarterPrompts onSelect={onSuggestion} /> : null}
    </div>
  );
}
