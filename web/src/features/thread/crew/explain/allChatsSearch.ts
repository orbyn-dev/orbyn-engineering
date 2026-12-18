import type { MessageHit } from "../../../../generated/MessageHit";
import type { MessageSearch } from "../../../../generated/MessageSearch";
import type { Project } from "../../../../generated/Project";
import type { Thread } from "../../../../generated/Thread";

/** The shared message search's per-request cap (GET /api/search/messages?limit=20, same as the command palette). */
export const ALL_CHATS_LIMIT = 20;

/** Which corpus the Explain Search reads: the loaded worker transcript, or the service's whole-message search. */
export type ExplainSearchScope = "worker" | "all";

export interface SnippetPart {
  text: string;
  match: boolean;
}

export interface AllChatsHitContext {
  /** The match's project name, or null when the project is not in the loaded workspace. */
  projectName: string | null;
  /** The match is in a project other than the open thread's project. */
  otherProject: boolean;
  /** The chat is in the loaded workspace, so opening it reuses normal thread navigation. */
  available: boolean;
  /** One honest line: project, other-project marker, unavailability and project-removed state. */
  label: string;
}

const escapeRegExp = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/**
 * Splits a service snippet around the matched words so the caller can draw each match as a mark.
 * Never builds HTML: the result is text parts, and the query words are treated as literals.
 */
export function snippetParts(snippet: string, words: readonly string[]): SnippetPart[] {
  const text = snippet;
  if (!text) return [];
  const needles = [...new Set(words.map((word) => word.trim()).filter((word) => word.length > 0))]
    .sort((left, right) => right.length - left.length);
  if (needles.length === 0) return [{ text, match: false }];
  let pattern: RegExp;
  try {
    pattern = new RegExp(needles.map(escapeRegExp).join("|"), "gi");
  } catch {
    return [{ text, match: false }];
  }
  const parts: SnippetPart[] = [];
  let last = 0;
  for (const match of text.matchAll(pattern)) {
    const at = match.index ?? 0;
    if (at > last) parts.push({ text: text.slice(last, at), match: false });
    parts.push({ text: match[0], match: true });
    last = at + match[0].length;
  }
  if (last < text.length) parts.push({ text: text.slice(last), match: false });
  return parts.length > 0 ? parts : [{ text, match: false }];
}

/** Words to highlight when the service omitted its own list: the trimmed query's lower-cased words. */
export function queryWords(query: string): string[] {
  return [...new Set(query.trim().toLowerCase().split(/\s+/).filter(Boolean))];
}

/**
 * Where one all-chats hit lives, read from the loaded workspace's own threads and projects.
 * A hit in a project other than the open thread's project says so; a hit whose chat is not in
 * the loaded workspace is marked unavailable (never opened as if it existed here).
 */
export function allChatsHitContext(
  hit: MessageHit,
  threads: Readonly<Record<string, Thread | undefined>>,
  projects: readonly Project[] | null | undefined,
  currentProjectId: string | null,
): AllChatsHitContext {
  const thread = threads[hit.thread_id];
  let projectName: string | null = null;
  const listed = projects?.find((project) => project.id === hit.project_id);
  if (listed) projectName = listed.name;
  else if (thread) {
    const threadProject = projects?.find((project) => project.id === thread.project_id);
    projectName = threadProject?.name ?? thread.removed_project_name ?? null;
  }
  const otherProject = currentProjectId !== null && hit.project_id !== currentProjectId;
  const available = thread !== undefined;
  const label = [
    projectName ?? "Project unavailable",
    otherProject ? "Other project" : null,
    !available ? "Chat unavailable in this workspace" : null,
    available && thread.project_removed ? "Project removed" : null,
  ].filter(Boolean).join(" · ");
  return { projectName, otherProject, available, label };
}

/** The count and cap note for one completed all-chats answer; never invents a match count. */
export function allChatsNote(search: MessageSearch): string {
  if (search.too_short) return "No word was long enough to search for. Enter a longer word to search across chats.";
  if (search.hits.length === 0) {
    return search.truncated
      ? "No matches in the chats read so far; the search hit its read limit. Narrow the search."
      : "No matches across chats.";
  }
  const count = search.hits.length;
  const matches = count + (count === 1 ? " match" : " matches");
  if (search.truncated) {
    return "Showing first " + matches + " across chats · more matched or too many chats to read them all; narrow the search.";
  }
  if (count >= ALL_CHATS_LIMIT) return "Showing first " + matches + " across chats · limit " + ALL_CHATS_LIMIT + ".";
  return matches + " across chats.";
}

/** Stable row identity for one all-chats hit. */
export function allChatsHitKey(hit: MessageHit): string {
  return hit.thread_id + ":" + hit.message_id + ":" + String(hit.seq);
}
