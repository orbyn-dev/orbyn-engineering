import type { Include, RunPageCheck, RunPageModel } from "./reportTypes";
import { isHead, sameHead } from "../stale";

const revision = (value: unknown) => isHead(value) ? value : null;

function passed(checks: RunPageCheck[] | null, commit: string): boolean {
  return !!checks?.length && checks.every((check) =>
    !check.withheld && check.outcome === "pass" && check.exitCode === 0 &&
    isHead(check.commit) && sameHead(check.commit, commit));
}

/** A recorded task result cannot certify a later revision, even when a separate proof exists. */
function recordedOutcome(model: RunPageModel): string {
  if (model.stateWord !== "Passed") return model.stateWord;
  const { commit, pull, currentHead } = model;
  if (!isHead(commit)) return "Needs review";
  if (currentHead && !isHead(currentHead)) return "Needs review";
  if (currentHead && !sameHead(currentHead, commit)) return "Historical";
  if (model.reportTruncated) return "Needs review";
  if (!model.finished || model.reportIncomplete || model.checksFailed || model.runTruncated ||
      model.findingsOmitted || model.findings.some((finding) => finding.blocks) ||
      !passed(model.checkList, commit)) return "Needs review";
  const heads = [commit, pull?.commit, pull?.head, pull?.proof?.head, currentHead,
    ...(model.checkList ?? []).map((check) => check.commit),
    ...(pull?.proof?.checks ?? []).map((check) => check.commit),
  ].filter((head) => head != null);
  const longest = heads.reduce((a, b) => a.length >= b.length ? a : b);
  if (heads.some((head) => !isHead(head) || !sameHead(head, longest))) return "Needs review";
  if (pull?.proof && (!sameHead(pull.proof.head, commit) || !pull.proof.passed ||
      !passed(pull.proof.checks, commit))) return "Needs review";
  return "Passed";
}

/** The task name and brief purpose can both repeat the original prompt. */
export function reportTitle(model: RunPageModel, include: Include): string {
  return include.prompt ? model.title : "Engineering report";
}

export function runReportSummary(model: RunPageModel) {
  return {
    outcome: recordedOutcome(model),
    owner: model.owner,
    commit: revision(model.commit),
    publishedHead: revision(model.pull?.head),
    proofHead: revision(model.pull?.proof?.head),
    currentHead: revision(model.currentHead),
  };
}

/** Select only cleaned display data. Never serialize the task, worker message, forge URL or proof payload. */
export function runPageJson(model: RunPageModel, include: Include): string {
  return JSON.stringify({
    version: 1,
    title: reportTitle(model, include),
    ...runReportSummary(model),
    crew: model.crew,
    round: model.round,
    generatedAt: model.generatedAt,
    pullNumber: model.pull?.number ?? null,
    notVerified: model.notVerified,
    truncated: model.reportTruncated || model.runTruncated || model.findingsOmitted > 0 ||
      (include.prompt && !!model.prompt?.truncated) || (include.diff && !!model.diff?.truncated),
    prompt: include.prompt ? model.prompt : undefined,
    plan: include.plan ? model.plan : undefined,
    route: include.route ? model.route : undefined,
    checks: include.checks ? model.checkList : undefined,
    diff: include.diff ? model.diff : undefined,
    findings: include.findings ? model.findings.map(({ where, claim, who, severity, check, status, blocks }) =>
      ({ where, claim, who, severity, check, status, blocks })) : undefined,
  }, null, 2);
}
