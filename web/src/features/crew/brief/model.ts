// The words and the failure mapping of "Start a crew" (frames block-ask-crew and block-start-crew): a failed command
// block becomes a goal, a brief and an evidence id, and the service's refusal becomes one plain sentence.
import { ApiFailure } from "../../../api/client";
import type { CrewTaskEvidence } from "../../../generated/CrewTaskEvidence";
import type { CrewTaskFromBrief } from "../../../generated/CrewTaskFromBrief";
import type { ProfileGrant } from "../../../generated/ProfileGrant";

/** One line of the goal, as the route takes it. */
export const GOAL_MAX = 200;
/** The most characters the brief may hold. */
export const BRIEF_MAX = 8000;

const GOAL_LENGTH = "Keep the goal to one line of 200 characters or fewer, and the brief under 8,000.";
const NOT_FOUND = "That terminal output is no longer available. Remove the attachment or run the command again.";
const FOLDER_UNTRUSTED = "Trust this folder before changing files in it.";
const CREW_OFF = "Crew Preview is off. Turn it on in Settings › Crew to start a crew.";
const TOO_SOON = "A crew was just started in this project. Wait a few seconds and try again.";
const REVISION_CONFLICT = "That profile changed. Pick it again before starting.";
const FALLBACK = "Could not start the crew. Try again.";

export interface CrewBriefProject {
  id: string;
  name: string;
}

/** A block's ids and the text the dialog needs to fill the goal, brief and chip. */
export interface CrewBriefBlock {
  command: string;
  exitCode: number;
  thread: string;
  terminal: string;
  block: string;
  /** How many output lines the block holds, or null while the web has not read them. */
  lineCount: number | null;
}

/** Everything one start needs; `profile` is sent only when the person chose one. */
export interface CrewBriefStart {
  project: string;
  goal: string;
  brief: string;
  evidence: CrewTaskEvidence | null;
  profile: string | null;
  seenRevision?: number | null;
  ackGrants?: ProfileGrant[];
}

/** One line: every run of whitespace becomes one space, and the ends are trimmed. */
export function oneLine(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

/** `text` cut to `max` characters at the last word boundary, never in the middle of a word. */
export function cutAtWord(text: string, max: number): string {
  const characters = Array.from(text);
  if (characters.length <= max) return text;
  const cut = characters.slice(0, max).join("");
  const space = Math.max(cut.lastIndexOf(" "), cut.lastIndexOf("\t"), cut.lastIndexOf("\n"));
  return (space > 0 ? cut.slice(0, space) : cut).trimEnd();
}

/** The goal: `Fix <command>, which exited <code>`. */
export function goalFor(block: Pick<CrewBriefBlock, "command" | "exitCode">): string {
  const subject = oneLine(block.command);
  const head = "Fix ";
  const tail = `, which exited ${block.exitCode}`;
  const room = GOAL_MAX - head.length - tail.length;
  const kept = room > 0 ? cutAtWord(subject, room) : subject;
  return cutAtWord(`${head}${kept}${tail}`, GOAL_MAX);
}

/** The brief names the command, its code and the project; it never carries output. */
export function briefFor(block: Pick<CrewBriefBlock, "command" | "exitCode">, projectName: string): string {
  return `${oneLine(block.command)} exited with code ${block.exitCode} in ${oneLine(projectName)}. Find the cause, fix it, and show that the command passes.`;
}

/** "Terminal output · <command> · exit <code> · <n> lines", without the count while it is unknown. */
export function evidenceLine(block: Pick<CrewBriefBlock, "command" | "exitCode" | "lineCount">): string {
  const lines = block.lineCount === null ? "" : ` · ${block.lineCount} ${block.lineCount === 1 ? "line" : "lines"}`;
  return `Terminal output · ${oneLine(block.command)} · exit ${block.exitCode}${lines}`;
}

/** The lines of kept output: a trailing newline does not make another line. */
export function lineCountOf(text: string): number {
  if (text === "") return 0;
  return text.replace(/\n$/, "").split("\n").length;
}

export interface StartFailure {
  /** The line above the buttons. */
  message: string;
  /** The start gap: Start crew stays disabled for five seconds. */
  tooSoon: boolean;
  /** The chosen profile's revision changed; reload profiles and ask the person to pick again. */
  revisionConflict?: boolean;
}

const serviceSentence = (failure: ApiFailure): string => failure.message.trim() || FALLBACK;

/**
 * The one sentence the dialog shows for a refusal. A service sentence is kept where the contract says so; a length
 * refusal gets the field rule, because the service's own sentence names caps the person cannot act on.
 */
export function failureOf(failure: unknown): StartFailure {
  if (!(failure instanceof ApiFailure)) return { message: FALLBACK, tooSoon: false };
  switch (failure.code) {
    case "invalid_input": {
      const message = serviceSentence(failure);
      return { message: /characters?|one line|too long|length|8,?000|\b200\b/i.test(message) ? GOAL_LENGTH : message, tooSoon: false };
    }
    case "not_found":
      return { message: NOT_FOUND, tooSoon: false };
    case "folder_untrusted":
      return { message: FOLDER_UNTRUSTED, tooSoon: false };
    case "crew_off":
      return { message: CREW_OFF, tooSoon: false };
    case "policy_denied":
      return { message: serviceSentence(failure), tooSoon: false };
    case "too_soon":
      return { message: TOO_SOON, tooSoon: true };
    case "revision_conflict":
      return { message: REVISION_CONFLICT, tooSoon: false, revisionConflict: true };
    default:
      return { message: serviceSentence(failure), tooSoon: false };
  }
}

/** The body the route takes: ids only for evidence, and no profile keys unless the person chose one. */
export function startBody(start: CrewBriefStart): CrewTaskFromBrief {
  return {
    project: start.project,
    goal: start.goal,
    brief: start.brief,
    ...(start.evidence === null ? {} : { evidence: start.evidence }),
    ...(start.profile === null ? {} : { profile: start.profile }),
    ...(start.seenRevision === null || start.seenRevision === undefined ? {} : { seen_revision: start.seenRevision }),
    ...(start.ackGrants && start.ackGrants.length > 0 ? { ack_grants: start.ackGrants } : {}),
  };
}
