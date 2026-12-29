import { Logo } from "../../../product/ui/Logo";
import { ChevronDown, ChevronRight } from "lucide-react";
import type { Project } from "../../../api/types";
import { SkillsNotice } from "../SkillsNotice";
import { PointAndChatTip } from "../pointAndChat/PointAndChatTip";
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
  onDismissTipFocus,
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
  onDismissTipFocus?: () => void;
}) {
  return (
    <div className="hero">
      <Logo size={64} />
      <h1 className="hero-title" aria-label={project ? `What should we build in ${project.name}?` : undefined} tabIndex={-1} data-page-title>
        {project ? (
          <>
            What should we build in{" "}
            <button
              type="button"
              aria-label={project.name}
              disabled={projectLocked}
              className="hero-project"
              aria-haspopup="listbox"
              aria-expanded={pickerOpen}
              onClick={(event) => onOpenPicker(event.currentTarget.getBoundingClientRect())}
            >
              <span>{project.name}?</span>
              <ChevronDown size={14} strokeWidth={1.5} aria-hidden />
            </button>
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
      <PointAndChatTip onDismissFocus={onDismissTipFocus} />
      {(project || pending) && !prompt && !naming ? (
        <details className="draft-ideas">
          <summary>
            <ChevronRight size={14} strokeWidth={1.75} className="draft-ideas-chevron" aria-hidden />
            Suggestions
          </summary>
          <StarterPrompts onSelect={onSuggestion} />
        </details>
      ) : null}
    </div>
  );
}
