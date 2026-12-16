import { describe, expect, it } from "vitest";
import type { MessageHit } from "../../../../../generated/MessageHit";
import type { MessageSearch } from "../../../../../generated/MessageSearch";
import type { Project } from "../../../../../generated/Project";
import type { Thread } from "../../../../../generated/Thread";
import { ALL_CHATS_LIMIT, allChatsHitContext, allChatsHitKey, allChatsNote, queryWords, snippetParts } from "../allChatsSearch";

const at = "2026-12-16T10:00:00Z";

const thread = (over: Partial<Thread> = {}): Thread => ({
  id: "t-1", project_id: "p-app", title: "Chat", engine: "claude", model: null, cwd: "/repo",
  worktree: null, skill_profile: null, active_run: null, last_run_state: null,
  created_at: at, updated_at: at, scratch: false, ...over,
});

const project = (id: string, name: string): Project => ({
  id, name, path: "/repo/" + id, trusted: true, is_git: true, created_at: at, managed: false, scratch: false,
});

const hit = (over: Partial<MessageHit> = {}): MessageHit => ({
  thread_id: "t-tools", thread_title: "Tool call states", project_id: "p-app",
  message_id: "m-1", seq: 4 as unknown as bigint, role: "assistant", ts: at,
  snippet: "The keyboard focus returns after Escape.", ...over,
});

const search = (over: Partial<MessageSearch> = {}): MessageSearch => ({
  hits: [], words: ["keyboard"], too_short: false, truncated: false, ...over,
});

describe("snippetParts", () => {
  it("marks each matched word case-insensitively and keeps the original snippet text", () => {
    expect(snippetParts("Keyboard focus and Escape handling", ["keyboard", "escape"])).toEqual([
      { text: "Keyboard", match: true },
      { text: " focus and ", match: false },
      { text: "Escape", match: true },
      { text: " handling", match: false },
    ]);
  });

  it("treats query words as literals and prefers the longer word at the same start", () => {
    expect(snippetParts("Fix C++ and [draft] (v2)", ["c++", "[draft]", "(v2)"])).toEqual([
      { text: "Fix ", match: false },
      { text: "C++", match: true },
      { text: " and ", match: false },
      { text: "[draft]", match: true },
      { text: " ", match: false },
      { text: "(v2)", match: true },
    ]);
    expect(snippetParts("focusing on focus", ["focus", "focusing"])).toEqual([
      { text: "focusing", match: true },
      { text: " on ", match: false },
      { text: "focus", match: true },
    ]);
  });

  it("falls back to one plain part when there are no words, and returns nothing for an empty snippet", () => {
    expect(snippetParts("A snippet", [])).toEqual([{ text: "A snippet", match: false }]);
    expect(snippetParts("A snippet", ["  "])).toEqual([{ text: "A snippet", match: false }]);
    expect(snippetParts("", ["keyboard"])).toEqual([]);
  });

  it("returns the query words lower-cased and de-duplicated as the highlight fallback", () => {
    expect(queryWords("  Keyboard   ESCAPE  keyboard ")).toEqual(["keyboard", "escape"]);
    expect(queryWords("   ")).toEqual([]);
  });
});

describe("allChatsHitContext", () => {
  const projects = [project("p-app", "orbyn-engineering-app"), project("p-site", "marketing-site")];

  it("names the project and marks a match in another project without hiding it", () => {
    const threads = { "t-tools": thread({ id: "t-tools" }), "t-site": thread({ id: "t-site", project_id: "p-site" }) };
    expect(allChatsHitContext(hit(), threads, projects, "p-app")).toEqual({
      projectName: "orbyn-engineering-app", otherProject: false, available: true, label: "orbyn-engineering-app",
    });
    expect(allChatsHitContext(hit({ thread_id: "t-site", project_id: "p-site" }), threads, projects, "p-app")).toEqual({
      projectName: "marketing-site", otherProject: true, available: true, label: "marketing-site · Other project",
    });
  });

  it("says a chat is unavailable when it is not in the loaded workspace and never claims it can be opened", () => {
    const threads = { "t-tools": thread({ id: "t-tools" }) };
    expect(allChatsHitContext(hit({ thread_id: "t-gone" }), threads, projects, "p-app")).toEqual({
      projectName: "orbyn-engineering-app", otherProject: false, available: false,
      label: "orbyn-engineering-app · Chat unavailable in this workspace",
    });
    expect(allChatsHitContext(hit({ thread_id: "t-gone", project_id: "p-unknown" }), threads, projects, "p-app")).toEqual({
      projectName: null, otherProject: true, available: false,
      label: "Project unavailable · Other project · Chat unavailable in this workspace",
    });
  });

  it("keeps a removed project name and marks the project removed; an unloaded project list stays Unknown", () => {
    const threads = { "t-old": thread({ id: "t-old", project_id: "p-old", project_removed: true, removed_project_name: "Old Project" }) };
    expect(allChatsHitContext(hit({ thread_id: "t-old", project_id: "p-old" }), threads, projects, "p-app")).toEqual({
      projectName: "Old Project", otherProject: true, available: true,
      label: "Old Project · Other project · Project removed",
    });
    expect(allChatsHitContext(hit(), { "t-tools": thread({ id: "t-tools" }) }, null, "p-app").label).toBe("Project unavailable");
  });
});

describe("allChatsNote", () => {
  it("reports too-short and empty answers honestly, including a truncated read with no rows", () => {
    expect(allChatsNote(search({ too_short: true }))).toBe("No word was long enough to search for. Enter a longer word to search across chats.");
    expect(allChatsNote(search())).toBe("No matches across chats.");
    expect(allChatsNote(search({ truncated: true }))).toBe("No matches in the chats read so far; the search hit its read limit. Narrow the search.");
  });

  it("counts matches and uses a showing-first note at the cap or when the service says more matched", () => {
    const hits = (count: number) => Array.from({ length: count }, (_, index) => hit({ message_id: "m-" + index }));
    expect(allChatsNote(search({ hits: hits(1) }))).toBe("1 match across chats.");
    expect(allChatsNote(search({ hits: hits(3) }))).toBe("3 matches across chats.");
    expect(allChatsNote(search({ hits: hits(2), truncated: true }))).toBe("Showing first 2 matches across chats · more matched or too many chats to read them all; narrow the search.");
    expect(allChatsNote(search({ hits: hits(1), truncated: true }))).toBe("Showing first 1 match across chats · more matched or too many chats to read them all; narrow the search.");
    expect(allChatsNote(search({ hits: hits(ALL_CHATS_LIMIT) }))).toBe("Showing first 20 matches across chats · limit 20.");
    expect(allChatsNote(search({ hits: hits(ALL_CHATS_LIMIT), truncated: true }))).toBe("Showing first 20 matches across chats · more matched or too many chats to read them all; narrow the search.");
  });

  it("builds a stable row key from thread, message and sequence", () => {
    expect(allChatsHitKey(hit({ seq: 12 as unknown as bigint }))).toBe("t-tools:m-1:12");
  });
});
