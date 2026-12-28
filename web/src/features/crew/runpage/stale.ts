import type { RunPageModel, RunPageProof, RunPagePull } from "./runExport";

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
  if (proof === null || !isHead(proof) || !isHead(current)) return null;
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
  if (proof === null || !isHead(current) || !isHead(proof.head)) return null;
  return sameHead(proof.head, current) ? proof : null;
}

/** Keep the pull request verdict before optional, length-capped report sections.
 * A later proof replaces the displayed checks, never the run's original commit. */
export function reportForHead(model: RunPageModel, current: string | null): RunPageModel {
  if (!model.pull || !isHead(current)) return model;
  const proof = provedOf(model.pull, current);
  const published = isHead(model.pull.head) ? model.pull.head : null;
  const original = "Run " + model.stateWord.toLowerCase() + (published ? " on " + published : "");
  if (proof) {
    const conclusive = model.finished && !proof.truncated && proof.checks.length > 0 && proof.checks.every((check) =>
      check.outcome === "pass" && isHead(check.commit) && sameHead(check.commit, proof.head) && sameHead(check.commit, current),
    );
    const verdict = !proof.passed ? "failed" : conclusive ? "passed" : "inconclusive";
    return {
      ...model,
      stateWord: "Checks " + verdict + " on " + current + " · " + original,
      tone: model.tone === "fail" || verdict === "passed" ? model.tone : "stop",
      checks: "Checks " + verdict + " on " + current,
      checksFailed: verdict !== "passed",
      checkList: proof.checks,
      runTruncated: model.runTruncated || proof.truncated === true,
    };
  }
  if (published && sameHead(published, current)) return model;
  return {
    ...model,
    stateWord: (published ? "Stale" : "Unverified") + " · current head " + current + " · " + original,
    tone: model.tone === "fail" ? "fail" : "stop",
    checks: model.checks ? "Historical: " + model.checks : null,
  };
}
