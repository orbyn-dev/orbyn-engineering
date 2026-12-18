import type { RunPageProof, RunPagePull } from "./runExport";

/** A commit hash as the forge writes it: seven to sixty-four hex digits. Anything else is not a head the page can compare. */
const HASH = /^[0-9a-f]{7,64}$/i;

/** Heads are drawn as the seven characters a person types and the forge shows. */
export const shortHead = (head: string): string => head.slice(0, 7).toLowerCase();

/** Whether a value is a head the page can compare: seven to sixty-four hex digits. */
export const isHead = (value: unknown): value is string => typeof value === "string" && HASH.test(value);

/** Two heads are the same commit when both are hashes and one is a prefix of the other (a short head against a full one). */
export const sameHead = (a: string, b: string): boolean => {
  const x = a.toLowerCase();
  const y = b.toLowerCase();
  return x.startsWith(y) || y.startsWith(x);
};

/** The two short heads a stale banner names (frame `runpage-stale`). */
export interface Stale {
  /** The head the proof covers: what the run published. */
  proof: string;
  /** The head the pull request is at now. */
  now: string;
}

/**
 * The proof is stale when the pull request has a head the run did not publish. Both heads must be known: the run's from its
 * run read, the pull request's from the pull request page's own read (the run read starts no process and asks no forge). A
 * missing, malformed or equal head shows nothing, never a guess. A short head matches a full one by its prefix.
 */
export function staleOf(pull: RunPagePull | null, current: string | null | undefined): Stale | null {
  const proof = pull?.head ?? null;
  if (proof === null || typeof current !== "string" || !isHead(proof) || !isHead(current)) return null;
  if (sameHead(proof, current)) return null;
  return { proof: shortHead(proof), now: shortHead(current) };
}

/**
 * The stored proof for the head the pull request is at now: the checks a person ran on exactly that commit. The run read stores
 * the proof by head and cannot know the pull request's, so this is the page's comparison. A proof for any other head, or no known
 * head to compare, covers nothing: the banner stays and the checks stay the earlier commit's.
 */
export function provedOf(pull: RunPagePull | null, current: string | null | undefined): RunPageProof | null {
  const proof = pull?.proof ?? null;
  if (proof === null || typeof current !== "string" || !isHead(current) || !isHead(proof.head)) return null;
  return sameHead(proof.head, current) ? proof : null;
}
