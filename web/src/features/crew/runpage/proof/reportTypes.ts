import type { CheckKind } from "../../../../generated/CheckKind";

export interface RunPageFinding {
  path: string;
  line: number;
  where: string;
  claim: string;
  who: string;
  severity: string;
  check: string;
  status: string;
  blocks: boolean;
}

/** The prompt the read quotes, cleaned again, with the note the frames put beside it. */
export interface RunPagePrompt {
  text: string;
  hidden: boolean;
  truncated: boolean;
  note: string;
}

/** One check the read carries. `command` and `proves` are never blank: the withholding or the absence is said. */
export interface RunPageCheck {
  command: string;
  proves: string;
  outcome: string;
  exitCode: number | null;
  duration: string | null;
  commit: string | null;
  /** The service withheld this check's key words until the task is final. */
  withheld: boolean;
  /** What a page check observed, as plain lines; empty for every other check and for a run stored before the detail existed. */
  evidence: string[];
}

export interface RunPageAddedCheck {
  id: string;
  kind: CheckKind;
  proves: string;
  doesNotProve: string | null;
  label: string;
  createdAt: string;
}

/** The checks a person ran on a head of the pull request (frame `runpage-stale`), as the run read stored them under that head. */
export interface RunPageProof {
  /** The full head the checks ran on, which the page compares with the pull request's own. */
  head: string;
  /** The verifier's verdict on that head. */
  passed: boolean;
  /** The checks of that run, in the page's order. */
  checks: RunPageCheck[];
}

/** One step of the worker's own plan, cleaned again. `status` is one of the three words the service sends; anything else waits. */
export interface RunPageStep {
  text: string;
  engine: string;
  status: "pending" | "running" | "completed";
}

/** One file in the task's local checkout diff, cleaned again. */
export interface RunPageDiffFile {
  path: string;
  status: "added" | "deleted" | "modified";
  added: number;
  removed: number;
}

/** The task's local git diff summary from the artifacts read, cleaned again and held to `LIST_CAP`. */
export interface RunPageDiff {
  base: string;
  files: RunPageDiffFile[];
  filesTotal: number;
  added: number;
  removed: number;
  truncated: boolean;
}

export interface RunPagePull {
  number: number | null;
  branch: string | null;
  commit: string | null;
  /** The head the run published to the forge, from the run read. */
  head: string | null;
  /** The forge's own address for the pull request, from the run read. */
  url: string | null;
  /** The newest proof stored for a head of this pull request; null when none ran or the read has none. */
  proof: RunPageProof | null;
}

export interface RunPageModel {
  title: string;
  owner: string;
  currentHead: string | null;
  reportIncomplete: boolean;
  reportTruncated: boolean;
  stateWord: string;
  tone: "ok" | "fail" | "run" | "stop";
  finished: boolean;
  crew: string;
  round: number;
  madeAt: string;
  generatedAt: string;
  route: string | null;
  checks: string | null;
  checksFailed: boolean;
  purpose: string;
  files: string[];
  budget: string;
  findings: RunPageFinding[];
  findingsOmitted: number;
  confirmed: number;
  gates: string[];
  merge: string | null;
  /** The run read was used: its prompt, checks, commit and pull request replace the Planned marks. */
  hasRun: boolean;
  prompt: RunPagePrompt | null;
  /** The checks the run read carries; null when there is no run read, so the page keeps its count-only Planned mark. */
  checkList: RunPageCheck[] | null;
  /** Persistent check definitions saved by a person from this closed task's report (`Saved · not run`). */
  addedChecks: RunPageAddedCheck[];
  /** What no check covered; null when there is no run read. */
  notVerified: string[] | null;
  commit: string | null;
  pull: RunPagePull | null;
  /** The worker's last plan from the run read (frame `runpage-plan-long`); empty when its engine reported none, null when there is no run read. */
  plan: RunPageStep[] | null;
  /** The task's local checkout diff from the artifacts read; null when there is no artifacts read or no diff. */
  diff: RunPageDiff | null;
  /** Why there is no diff (`no_checkout`, `no_base`, `unreadable`) when the artifacts read reported one. */
  diffAbsent: string | null;
  /** The run read cut a list at its cap. */
  runTruncated: boolean;
  /** The sections this page cannot fill, named so the page never implies them. */
  planned: string[];
}

/** The optional sections a person chooses (frame `runpage-publish-menu`). The result is always in; every one is on when a
 * caller names no choice, so the page and the comment stay what they were. */
export interface Include { plan: boolean; route: boolean; checks: boolean; findings: boolean; diff: boolean; prompt: boolean }
