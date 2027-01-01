import { Check, ChevronDown, FolderGit2 } from "lucide-react";
import { useRef, useState } from "react";
import { create } from "zustand";
import { useThreadLogs } from "../../product/state/threadLogs";
import { ContextMenu, NativeButton } from "../../ui/native";
import { useThreadRepos } from "./api";
import type { ThreadRepo } from "./contract";
import { plain } from "./model";

/** Which repository each multi-repository thread's Git menu and pickers act on. Kept in memory for the session only. */
const useChosen = create<{ picked: Record<string, string>; pick(threadId: string, repoId: string | null): void }>((set) => ({
  picked: {},
  pick: (threadId, repoId) => set((state) => {
    const next = { ...state.picked };
    if (repoId === null) delete next[threadId]; else next[threadId] = repoId;
    return { picked: next };
  }),
}));

/** Puts the choice back to the primary (or another repository) from outside a component's render. */
export const chooseRepo = (threadId: string, repoId: string | null) => useChosen.getState().pick(threadId, repoId);

/** A name from the service, one line of plain text and at most this many code points. */
const NAME_CAP = 48;
const ID_TAG_CAP = 12;

export interface RepoChoiceLabel {
  display: string;
  full: string;
}

/** Codepoint-safe middle truncation so shared-prefix names keep their distinguishing suffix. */
function sliceMiddle(chars: readonly string[], cap: number): string {
  if (chars.length <= cap) return chars.join("");
  if (cap <= 1) return chars.slice(0, Math.max(0, cap)).join("");
  const start = Math.floor((cap - 1) / 2);
  const end = cap - 1 - start;
  return `${chars.slice(0, start).join("")}…${chars.slice(chars.length - end).join("")}`;
}

export const repoLabel = (name: string) => sliceMiddle(Array.from(plain(name)), NAME_CAP);

function groupIndicesBy(values: readonly string[], subset?: readonly number[]): number[][] {
  const byValue = new Map<string, number[]>();
  const indices = subset ?? values.map((_, index) => index);
  for (const idx of indices) {
    const value = values[idx]!;
    const bucket = byValue.get(value);
    if (bucket) bucket.push(idx);
    else byValue.set(value, [idx]);
  }
  return [...byValue.values()];
}

const isWordChar = (ch: string | undefined) => ch !== undefined && /[\p{L}\p{N}]/u.test(ch);
const MAX_TOKEN_SNAP = 10;

/** Keeps shared anchors and the differing middle segment when names share both prefix and suffix. */
function compactDiffLabel(
  chars: readonly string[],
  group: readonly (readonly string[])[],
  cap: number,
): string {
  if (chars.length <= cap) return chars.join("");
  if (group.length < 2) return sliceMiddle(chars, cap);

  const minLen = Math.min(...group.map((g) => g.length));
  let commonPrefix = 0;
  while (commonPrefix < minLen && group.every((g) => g[commonPrefix] === chars[commonPrefix])) {
    commonPrefix++;
  }

  let commonSuffix = 0;
  while (
    commonSuffix < minLen - commonPrefix &&
    group.every((g) => g[g.length - 1 - commonSuffix] === chars[chars.length - 1 - commonSuffix])
  ) {
    commonSuffix++;
  }

  // Snap shared prefix/suffix boundaries out to word separators so short differing tokens (e.g. "alpha"/"beta") stay whole.
  const midBudget = (p: number, s: number) => {
    const left = p > 0 ? Math.min(p, 8) : 0;
    const right = s > 0 ? Math.min(s, 8) : 0;
    const reserve = left + right + (left === 0 || right === 0 ? 1 : 0);
    return Math.max(8, cap - reserve);
  };

  if (commonPrefix > 0 && isWordChar(chars[commonPrefix - 1])) {
    let candidate = commonPrefix;
    while (candidate > 0 && commonPrefix - candidate < MAX_TOKEN_SNAP && isWordChar(chars[candidate - 1])) {
      candidate--;
    }
    if (
      (candidate === 0 || !isWordChar(chars[candidate - 1])) &&
      chars.length - candidate - commonSuffix <= midBudget(candidate, commonSuffix)
    ) {
      commonPrefix = candidate;
    }
  }

  if (commonSuffix > 0 && isWordChar(chars[chars.length - commonSuffix])) {
    let candidate = commonSuffix;
    while (candidate > 0 && commonSuffix - candidate < MAX_TOKEN_SNAP && isWordChar(chars[chars.length - candidate])) {
      candidate--;
    }
    if (
      (candidate === 0 || !isWordChar(chars[chars.length - candidate])) &&
      chars.length - commonPrefix - candidate <= midBudget(commonPrefix, candidate)
    ) {
      commonSuffix = candidate;
    }
  }

  const mid = chars.slice(commonPrefix, chars.length - commonSuffix);
  if (mid.length === 0) return sliceMiddle(chars, cap);

  const hasPrefix = commonPrefix > 0;
  const hasSuffix = commonSuffix > 0;
  if (!hasPrefix && !hasSuffix) return sliceMiddle(chars, cap);

  const midMax = midBudget(commonPrefix, commonSuffix);
  const midSlice = mid.slice(0, midMax);
  const midCut = midSlice.length < mid.length;
  const rem = cap - midSlice.length;

  let headLen = 0;
  let tailLen = 0;
  let leftEllipsis = "";
  let rightEllipsis = "";

  if (hasPrefix && !hasSuffix) {
    const endReserve = midCut ? 1 : 0;
    if (commonPrefix <= rem - endReserve) {
      headLen = commonPrefix;
    } else {
      headLen = Math.max(0, rem - 1 - endReserve);
      leftEllipsis = "…";
    }
    rightEllipsis = midCut ? "…" : "";
  } else if (!hasPrefix && hasSuffix) {
    if (!midCut && commonSuffix <= rem) {
      tailLen = commonSuffix;
    } else {
      tailLen = Math.max(0, rem - 1);
      rightEllipsis = "…";
    }
  } else {
    const avail = Math.max(0, rem - 2);
    const half = Math.floor(avail / 2);
    if (commonPrefix <= half) {
      headLen = commonPrefix;
      tailLen = Math.min(commonSuffix, Math.max(0, rem - 1 - headLen));
      rightEllipsis = midCut || tailLen < commonSuffix ? "…" : "";
    } else if (!midCut && commonSuffix <= avail - half) {
      tailLen = commonSuffix;
      headLen = Math.min(commonPrefix, Math.max(0, rem - 1 - tailLen));
      leftEllipsis = headLen < commonPrefix ? "…" : "";
    } else {
      headLen = Math.min(commonPrefix, half);
      tailLen = Math.min(commonSuffix, avail - headLen);
      if (tailLen < avail - half) headLen = Math.min(commonPrefix, avail - tailLen);
      leftEllipsis = headLen < commonPrefix ? "…" : "";
      rightEllipsis = midCut || tailLen < commonSuffix ? "…" : "";
    }
  }

  return (
    chars.slice(0, headLen).join("") +
    leftEllipsis +
    midSlice.join("") +
    rightEllipsis +
    (tailLen > 0 ? chars.slice(chars.length - tailLen).join("") : "")
  );
}

function shortIdTags(repos: readonly ThreadRepo[]): string[] {
  const idChars = repos.map((repo, index) => Array.from(plain(repo.repo_id) || `#${index + 1}`));
  const tags = idChars.map((chars) => sliceMiddle(chars, ID_TAG_CAP));
  for (let pass = 0; pass < 4; pass++) {
    let refined = false;
    for (const group of groupIndicesBy(tags)) {
      if (group.length < 2) continue;
      const groupChars = group.map((idx) => idChars[idx]!);
      if (new Set(groupChars.map((c) => c.join(""))).size < 2) continue;
      for (const idx of group) {
        const next = compactDiffLabel(idChars[idx]!, groupChars, ID_TAG_CAP);
        if (next !== tags[idx]) {
          tags[idx] = next;
          refined = true;
        }
      }
    }
    if (!refined) break;
  }
  return tags;
}

/**
 * Computes unambiguous visible (`display`, capped at `NAME_CAP` code points) and accessible (`full`) labels for a
 * repository list, keyed by `repo_id`. Guarantees every repository in the list has both a unique `display` and a unique `full`.
 */
export function repoChoiceLabels(repos: readonly ThreadRepo[]): Map<string, RepoChoiceLabel> {
  const result = new Map<string, RepoChoiceLabel>();
  if (repos.length === 0) return result;

  const baseNames = repos.map((repo, index) => plain(repo.name) || plain(repo.repo_id) || `Repository ${index + 1}`);
  const branches = repos.map((repo) => plain(repo.branch));
  const idTags = shortIdTags(repos);
  const fulls = [...baseNames];

  for (const group of groupIndicesBy(baseNames)) {
    if (group.length < 2) continue;
    const distinctBranches = new Set(group.map((idx) => branches[idx]).filter(Boolean));
    if (distinctBranches.size > 1) {
      for (const idx of group) {
        if (branches[idx]) fulls[idx] = `${baseNames[idx]} (${branches[idx]})`;
      }
    }
    for (const subGroup of groupIndicesBy(fulls, group)) {
      if (subGroup.length < 2) continue;
      for (const idx of subGroup) {
        const branch = branches[idx];
        fulls[idx] =
          distinctBranches.size > 1 && branch
            ? `${baseNames[idx]} (${branch} · ${idTags[idx]})`
            : `${baseNames[idx]} (${idTags[idx]})`;
      }
    }
  }

  for (const group of groupIndicesBy(fulls)) {
    if (group.length < 2) continue;
    for (const idx of group) {
      fulls[idx] = `${fulls[idx]} (${idTags[idx]})`;
    }
  }

  const usedFull = new Set<string>();
  for (let i = 0; i < repos.length; i++) {
    let candidate = fulls[i]!;
    while (usedFull.has(candidate)) {
      candidate = `${candidate} (#${i + 1})`;
    }
    fulls[i] = candidate;
    usedFull.add(candidate);
  }

  const fullChars = fulls.map((text) => Array.from(text));
  const displays = fullChars.map((chars) => sliceMiddle(chars, NAME_CAP));

  for (let pass = 0; pass < 6; pass++) {
    let refined = false;
    for (const group of groupIndicesBy(displays)) {
      if (group.length < 2) continue;
      const groupChars = group.map((idx) => fullChars[idx]!);
      for (const idx of group) {
        const next = compactDiffLabel(fullChars[idx]!, groupChars, NAME_CAP);
        if (next !== displays[idx]) {
          displays[idx] = next;
          refined = true;
        }
      }
    }
    if (!refined) break;
  }

  for (const group of groupIndicesBy(displays)) {
    if (group.length < 2) continue;
    for (const idx of group) {
      const suffix = Array.from(` (${idTags[idx]})`);
      const prefixCap = Math.max(4, NAME_CAP - suffix.length);
      displays[idx] = `${sliceMiddle(fullChars[idx]!, prefixCap)}${suffix.join("")}`;
    }
  }

  const usedDisplay = new Set<string>();
  for (let i = 0; i < repos.length; i++) {
    let candidate = displays[i]!;
    let attempt = 1;
    while (usedDisplay.has(candidate)) {
      const tag = attempt === 1 ? `#${i + 1}` : `#${i + 1}-${attempt}`;
      const suffix = Array.from(` (${tag})`);
      const prefixCap = Math.max(4, NAME_CAP - suffix.length);
      candidate = `${sliceMiddle(fullChars[i]!, prefixCap)}${suffix.join("")}`;
      attempt++;
    }
    displays[i] = candidate;
    usedDisplay.add(candidate);
    result.set(repos[i]!.repo_id, { display: candidate, full: fulls[i]! });
  }

  return result;
}

/** The thread's primary repository (`repos[0]`, position 0), matching `orbyn-core`'s `scoped_thread`. */
export const threadPrimaryRepoId = (
  repos: readonly Pick<ThreadRepo, "repo_id">[],
): string | undefined => repos[0]?.repo_id;

/**
 * The `repo_id` a multi-repository thread's read or write sends for `repoId`: `undefined` for `repos[0]`
 * (which `orbyn-core` resolves when `repo_id` is omitted), and `repoId` for every other repository.
 */
export const threadWireRepoId = (
  repos: readonly Pick<ThreadRepo, "repo_id">[],
  repoId: string,
): string | undefined => (repos[0]?.repo_id === repoId ? undefined : repoId);

/**
 * The repository the Git menu and the branch and commit pickers act on. For an ordinary thread (or a thread in one repository) there
 * is nothing to choose: `multi` is false, `selected` is `null` and `repoId` is `undefined`, so no call carries a `repo_id`.
 * For a thread in several repositories `selected` is always one of them, the primary until the person picks another, and `repoId`
 * is the `repo_id` every read and write sends: `undefined` for the primary repository (`repos[0]`), the repository's id for any other.
 */
export interface RepoChoice {
  multi: boolean;
  repos: ThreadRepo[];
  selected: ThreadRepo | null;
  /** The thread's primary repository: the service's first (`repos[0]`, position 0). Null without a choice. */
  primary: ThreadRepo | null;
  /** The `repo_id` every call for the selected repository sends: undefined for the primary repository (`repos[0]`), whose calls leave it out. */
  repoId: string | undefined;
  /** False until the thread repository read has answered (or failed/404'd). */
  settled: boolean;
  /** True when the thread repository read failed with a non-404 error. */
  failed: boolean;
  threadId: string;
  choose(repoId: string | null): void;
  reload(): void;
}

/** The choice over a repository list the caller already holds (the Changes panel reads it for its groups). */
export function usePickedRepo(threadId: string, repos: ThreadRepo[] | null, reload: () => void = () => {}, settled = true, failed = false): RepoChoice {
  const pickedId = useChosen((state) => state.picked[threadId]);
  const pick = useChosen((state) => state.pick);
  const list = repos ?? [];
  const multi = list.length >= 2;
  // `orbyn-core` resolves an omitted `repo_id` to `repos[0]` (position 0), which is only the project's own
  // repository when it was included at thread start; a project added later is appended after it.
  const primary = multi ? list[0]! : null;
  const selected = multi ? list.find((repo) => repo.repo_id === pickedId) ?? primary : null;
  const repoId = selected ? threadWireRepoId(list, selected.repo_id) : undefined;
  return { multi, repos: list, selected, primary, repoId, settled, failed, threadId, choose: (id) => pick(threadId, id), reload };
}

/** Reads the thread's repositories and the choice over them; an ordinary thread reads a `404` and gets no chooser and no `repo_id`. */
export function useRepoChoice(threadId: string): RepoChoice {
  const version = useThreadLogs((state) => state.diffVersion[threadId] ?? 0);
  const { repos, settled, failed, reload } = useThreadRepos(threadId, version);
  return usePickedRepo(threadId, repos, reload, settled, failed);
}

/**
 * The visible repository choice: one chip naming the selected repository, a menu of the thread's repositories under it. Draws nothing
 * for a thread that works in one repository or none. A repository that is not trusted can be chosen; its actions are then refused.
 */
export function RepoChooser({ choice }: { choice: RepoChoice }) {
  const [menuOpen, setMenuOpen] = useState(false);
  const chipRef = useRef<HTMLButtonElement>(null);
  if (!choice.multi || !choice.selected) return null;
  const labels = repoChoiceLabels(choice.repos);
  const selectedLabel = labels.get(choice.selected.repo_id) ?? {
    display: repoLabel(choice.selected.name),
    full: plain(choice.selected.name),
  };
  return (
    <>
      <NativeButton
        ref={chipRef}
        variant="ghost"
        size="sm"
        className="repos-chip"
        aria-label={`Repository: ${selectedLabel.full}`}
        title={selectedLabel.full}
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        icon={<FolderGit2 size={14} aria-hidden />}
        onClick={() => setMenuOpen((prev) => !prev)}
      >
        <span className="repos-chip-label">{selectedLabel.display}</span>
        <ChevronDown size={12} aria-hidden />
      </NativeButton>
      <ContextMenu
        anchorRef={chipRef}
        open={menuOpen}
        ariaLabel="Repository"
        sections={[{
          id: "repos",
          label: "Act on repository",
          items: choice.repos.map((repo) => {
            const selected = repo.repo_id === choice.selected?.repo_id;
            const itemLabel = labels.get(repo.repo_id) ?? {
              display: repoLabel(repo.name),
              full: plain(repo.name),
            };
            return {
              id: repo.repo_id,
              label: itemLabel.display,
              checked: selected,
              icon: selected ? <Check size={14} data-selected-check="true" aria-hidden /> : undefined,
              ...(repo.trusted ? {} : { description: "Not trusted" }),
              onSelect: () => choice.choose(repo.repo_id),
            };
          }),
        }]}
        onClose={() => setMenuOpen(false)}
      />
    </>
  );
}
