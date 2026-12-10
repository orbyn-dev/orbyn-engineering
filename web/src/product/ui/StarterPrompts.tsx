import { Eye, GitPullRequest, Sparkles, XCircle } from "lucide-react";
import "./starterPrompts.css";

/** Starting points that only fill the message; sending is still the person's call. */
export const STARTER_PROMPTS = [
  { icon: XCircle, label: "Fix a failing test", text: "Find and fix a failing test." },
  { icon: GitPullRequest, label: "Review an open pull request", text: "Review the open pull request." },
  { icon: Eye, label: "Explain this codebase", text: "Explain how this codebase is organised." },
  { icon: Sparkles, label: "Use a skill", text: "$" },
] as const;

/** Starter prompt chip group for empty hero composers; selecting fills the draft without sending. */
export function StarterPrompts({ onSelect }: { onSelect: (text: string) => void }) {
  return (
    <div className="draft-suggestions" role="group" aria-label="Suggestions">
      {STARTER_PROMPTS.map(({ icon: Icon, label, text }) => (
        <button key={label} type="button" onClick={() => onSelect(text)}>
          <Icon size={14} aria-hidden />
          {label}
        </button>
      ))}
    </div>
  );
}
