import type { RunPagePull } from "./runExport";

/** A commit hash as the forge writes it: seven to sixty-four hex digits. Anything else is not a head the page can compare. */
const HASH = /^[0-9a-f]{7,64}$/i;

/** Heads are drawn as the seven characters a person types and the forge shows. */
export const shortHead = (head: string): string => head.slice(0, 7).toLowerCase();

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
  if (proof === null || typeof current !== "string" || !HASH.test(proof) || !HASH.test(current)) return null;
  const a = proof.toLowerCase();
  const b = current.toLowerCase();
  if (a.startsWith(b) || b.startsWith(a)) return null;
  return { proof: shortHead(a), now: shortHead(b) };
}
