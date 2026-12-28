// The Run page of a Crew task (W11): a static HTML page and a short Markdown comment, both built here, on this device, from
// the Flow task read the app already has and, when the service answers it, the task's run read. Nothing is uploaded and
// nothing is written to a route. Every piece of text is untrusted (a task name, a brief, a check's command, a finding's
// claim): it is cleaned (control characters, key-shaped words and machine paths hidden, length capped) and then escaped for
// the format it goes into.
import type { CheckKind } from "../../../generated/CheckKind";
import type { FlowRunAddedCheck } from "../../../generated/FlowRunAddedCheck";
import type { FlowRunCheck } from "../../../generated/FlowRunCheck";
import type { FlowRunPage } from "../../../generated/FlowRunPage";
import type { FlowRunProof } from "../../../generated/FlowRunProof";
import type { FlowTaskArtifacts } from "../../../generated/FlowTaskArtifacts";
import type { FlowTaskDetail } from "../../../generated/FlowTaskDetail";
import { cellOf, decidedBy, plain } from "../flow/live/model";
import { checkWord, findingStatusWord } from "../map/model";
import { cleanText, escapeHtml, escapeMd, fileNameOf, utc } from "./sanitize";
import { pageEvidence, pageEvidenceCut } from "./pageEvidence";

export { cleanText, fileNameOf, utc };

/** What a check whose command or proves line the service withheld says until the task is final. */
export const WITHHELD = "Withheld until the run finishes.";
/** A final task whose check text the service does not carry still gets a value, never a blank. */
export const NOT_RECORDED = "Not recorded.";
/** The line the PR comment adds once a file was saved, and never a path: a path would carry the person's name and folders
 * into the pull request (frame `runpage-publish-menu`). */
export const SAVED_ON_DEVICE = "Run page saved on this device";

/** The most characters of one cleaned text, by where it is shown. */
const CAP = { title: 120, line: 300, short: 60, check: 300, prompt: 2000, commit: 80, plan: 200 } as const;
/** The most plan steps the page keeps, the service's own cap. */
const PLAN_CAP = 30;
/** The most findings, gates and files the page lists. */
const LIST_CAP = 50;
/** The longest PR comment. The forge's own limit is far above it. */
export const RUN_COMMENT_CAP = 4000;

const STATES: Record<string, { word: string; tone: "ok" | "fail" | "run" | "stop" }> = {
  passed: { word: "Passed", tone: "ok" },
  failed: { word: "Failed", tone: "fail" },
  stopped: { word: "Stopped", tone: "fail" },
  cancelled: { word: "Cancelled", tone: "stop" },
};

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

const textOrNull = (text: string | null | undefined, cap: number): string | null => {
  const cleaned = cleanText(typeof text === "string" ? text : "", cap);
  return cleaned === "" ? null : cleaned;
};

/** `4 s`, `22 s`, `1 min 48 s`: a duration the read carries, never a made-up zero. */
const durationText = (ms: number | null | undefined): string | null => {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) return null;
  if (ms < 1000) return `${Math.round(ms)} ms`;
  const seconds = ms / 1000;
  if (seconds < 60) return `${Number.isInteger(seconds) ? seconds : seconds.toFixed(1)} s`;
  const minutes = Math.floor(seconds / 60);
  const rest = Math.round(seconds % 60);
  return rest === 0 ? `${minutes} min` : `${minutes} min ${rest} s`;
};

/** The note the frames put beside a quoted prompt. A hidden value and a cut are both said, never implied. */
function promptNote(hidden: boolean, truncated: boolean): string {
  if (hidden && truncated) return "Your words. A value was hidden because it looked like a key, and the brief was cut at this page’s length.";
  if (hidden) return "Your words. A value was hidden because it looked like a key.";
  if (truncated) return "Your words. The brief was cut at this page’s length.";
  return "Your words.";
}

/** The plan the read carries, cleaned again and held to its cap. A step with no words is not a step. */
function planOf(run: FlowRunPage): RunPageStep[] {
  const steps: RunPageStep[] = [];
  for (const one of (run.plan ?? []).slice(0, PLAN_CAP)) {
    const text = cleanText(one.step ?? "", CAP.plan);
    if (text === "") continue;
    const status = one.status === "completed" || one.status === "running" ? one.status : "pending";
    steps.push({ text, engine: cleanText(one.engine ?? "", CAP.short), status });
  }
  return steps;
}

const safeCount = (value: unknown): number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0 ? value : 0;

/** The local git diff summary the artifacts read carries, cleaned again and held to `LIST_CAP`. */
function diffOf(artifacts?: FlowTaskArtifacts): RunPageDiff | null {
  const diff = artifacts?.diff;
  if (!diff) return null;
  const rawFiles = Array.isArray(diff.files) ? diff.files : [];
  const files: RunPageDiffFile[] = [];
  for (const one of rawFiles.slice(0, LIST_CAP)) {
    const path = cleanText(one.path ?? "", CAP.line);
    if (path === "") continue;
    const status = one.status === "added" || one.status === "deleted" ? one.status : "modified";
    files.push({
      path,
      status,
      added: safeCount(one.added),
      removed: safeCount(one.removed),
    });
  }
  const filesTotal = Math.max(files.length, safeCount(diff.files_total));
  return {
    base: textOrNull(diff.base, CAP.commit) ?? "",
    files,
    filesTotal,
    added: safeCount(diff.added),
    removed: safeCount(diff.removed),
    truncated: diff.truncated === true || rawFiles.length > LIST_CAP || filesTotal > files.length,
  };
}

/** One check, cleaned again. The task's `finished` is the signal: until it is final its key words are withheld, even if an
 * older service still sends them. A final task's empty text is said as not recorded, never left blank. */
function checkOf(check: FlowRunCheck, finished: boolean): RunPageCheck {
  const label = cleanText(check.label ?? "", CAP.check);
  const proves = cleanText(check.proves ?? "", CAP.check);
  return {
    command: finished ? label || NOT_RECORDED : WITHHELD,
    proves: finished ? proves || NOT_RECORDED : WITHHELD,
    outcome: cleanText(check.outcome ?? "", 40) || NOT_RECORDED,
    exitCode: typeof check.exit_code === "number" && Number.isSafeInteger(check.exit_code) && check.exit_code >= 0 ? check.exit_code : null,
    duration: durationText(check.duration_ms),
    commit: textOrNull(check.commit, CAP.commit),
    withheld: !finished,
    evidence: finished ? pageEvidence(check.page, cleanText) : [],
  };
}

/** A check that broke: it failed or could not run, so it did not pass. The core's own rule (`flow::cells`), and a skipped
 * check is neither a pass nor a break. */
const broke = (one: RunPageCheck): boolean => one.outcome === "fail" || one.outcome === "error";

/** The checks in the order the page lists them: the ones that broke lead, then the rest in the read's own order, so a
 * failed run never makes a reader scroll past a passing check to find the one that stopped it (frame `runpage-failed`). */
const brokeFirst = (checks: RunPageCheck[]): RunPageCheck[] => [...checks.filter(broke), ...checks.filter((one) => !broke(one))];

/** The forge's address as the page may show it: plain text of one http or https address, else none. */
const webAddress = (url: string | null | undefined): string | null => {
  const cleaned = textOrNull(url, CAP.line);
  return cleaned !== null && /^https?:\/\/\S+$/.test(cleaned) ? cleaned : null;
};

/** The stored proof, cleaned again. One whose head is not a hash or whose verdict is not `passed` or `failed` is ignored, never guessed at. */
export function proofOf(proof: FlowRunProof | null | undefined, finished: boolean): RunPageProof | null {
  if (!proof || typeof proof.head !== "string" || !/^[0-9a-f]{7,64}$/i.test(proof.head)) return null;
  if (proof.outcome !== "passed" && proof.outcome !== "failed") return null;
  const checks = Array.isArray(proof.checks) ? proof.checks : [];
  if (checks.some((check) => !check || typeof check.label !== "string" || typeof check.proves !== "string" ||
      typeof check.commit !== "string" || typeof check.outcome !== "string")) return null;
  return {
    head: proof.head.toLowerCase(),
    passed: proof.outcome === "passed",
    checks: brokeFirst(checks.slice(0, LIST_CAP).map((check) => checkOf(check, finished))),
  };
}

const isFinalState = (state: string): boolean => state === "passed" || state === "stopped" || state === "cancelled";

function addedCheckOf(check: FlowRunAddedCheck): RunPageAddedCheck | null {
  const id = cleanText(check.id ?? "", CAP.short);
  const label = cleanText(check.label ?? "", CAP.check);
  const proves = cleanText(check.proves ?? "", CAP.check);
  if (id === "" || label === "" || proves === "") return null;
  return {
    id,
    kind: check.kind,
    proves,
    doesNotProve: textOrNull(check.does_not_prove, CAP.check),
    label,
    createdAt: cleanText(check.created_at ?? "", CAP.short),
  };
}

/** What the page and the comment say, from one Flow task read and, when the service answers them, the run and artifacts reads. */
export function runPageModel(detail: FlowTaskDetail, now: string, run?: FlowRunPage, artifacts?: FlowTaskArtifacts, currentHead?: string | null): RunPageModel {
  const { row } = detail;
  if (run && (run.task !== row.id || run.crew !== detail.crew)) run = undefined;
  if (artifacts && (artifacts.task !== row.id || artifacts.crew !== detail.crew)) artifacts = undefined;
  const state = STATES[row.state] ?? { word: "In progress", tone: "run" as const };
  const finished = run ? run.finished === true : isFinalState(row.state);
  const checks = cellOf(row, "checks");
  const confirmed = detail.findings.filter((one) => one.check === "confirmed").length;
  const runChecks = run ? brokeFirst(run.checks.slice(0, LIST_CAP).map((check) => checkOf(check, run.finished))) : null;
  const proofChecks = run?.pull?.proof?.checks;
  const proofCut = Array.isArray(proofChecks) && (proofChecks.length > LIST_CAP || proofChecks.some((check) => pageEvidenceCut(check?.page)));
  const rawAddedChecks = run && run.finished === true && Array.isArray(run.added_checks) ? run.added_checks : [];
  const addedChecks = rawAddedChecks
    .slice(0, LIST_CAP)
    .map(addedCheckOf)
    .filter((one): one is RunPageAddedCheck => one !== null);
  const promptText = run?.prompt ? cleanText(run.prompt.text ?? "", CAP.prompt) : "";
  const pull = run?.pull
    ? {
        number: typeof run.pull.number === "number" && Number.isSafeInteger(run.pull.number) && run.pull.number > 0 ? run.pull.number : null,
        branch: textOrNull(run.pull.branch, CAP.line),
        commit: textOrNull(run.pull.commit, CAP.commit),
        head: textOrNull(run.pull.head, CAP.commit),
        url: webAddress(run.pull.url),
        proof: proofOf(run.pull.proof, run.finished),
      }
    : null;
  return {
    title: cleanText(row.name || "Untitled task", CAP.title),
    owner: cleanText(row.owner ?? "", CAP.short),
    currentHead: textOrNull(currentHead, CAP.commit),
    reportTruncated: proofCut || !!run?.checks.some((check) => pageEvidenceCut(check.page)) ||
      detail.truncated || !!artifacts?.truncated || (run?.plan?.length ?? 0) > PLAN_CAP,
    reportIncomplete: run?.state !== row.state || artifacts?.finished === false ||
      (checks.passed != null && checks.of != null && (checks.passed !== checks.of || checks.of !== runChecks?.length)) ||
      // Artifact checks span earlier attempts. Only the run identifies the latest verification round.
      (run?.pull?.proof != null && !pull?.proof),
    stateWord: state.word,
    tone: state.tone,
    finished,
    crew: cleanText(detail.crew, CAP.short),
    round: row.round,
    madeAt: utc(row.updated_at),
    generatedAt: utc(now),
    route: detail.route ? [detail.route.engine, detail.route.model, detail.route.tier].map((part) => cleanText(part, CAP.short)).join(" · ") : null,
    checks: checks.passed != null && checks.of != null ? `${checks.passed} of ${checks.of} passed` : null,
    checksFailed: checks.state === "failed",
    purpose: cleanText(detail.brief.purpose, 600),
    files: detail.brief.files.slice(0, LIST_CAP).map((file) => cleanText(file, CAP.line)),
    budget: `${detail.brief.budget_turns} turns · ${detail.brief.budget_minutes} min`,
    findings: detail.findings.slice(0, LIST_CAP).map((one) => {
      const line = typeof one.line === "number" && Number.isSafeInteger(one.line) && one.line > 0 ? one.line : 0;
      return {
        path: cleanText(one.path, CAP.line),
        line,
        where: cleanText(`${one.path}${line > 0 ? `:${line}` : ""}`, CAP.line),
        claim: cleanText(one.claim, CAP.line),
        who: cleanText(`${one.lane} · round ${one.round}`, CAP.short),
        severity: cleanText(one.severity, 20),
        check: checkWord(cleanText(one.check, 30)),
        status: findingStatusWord(cleanText(one.status, 30)),
        blocks: one.blocks,
      };
    }),
    findingsOmitted: Math.max(0, detail.findings.length - LIST_CAP),
    confirmed,
    gates: detail.gates.slice(0, LIST_CAP).map((gate) => cleanText(`${gate.stage}: ${plain(gate.decision)} · decided by ${decidedBy(gate)}`, CAP.line)),
    merge: detail.merge ? cleanText(`${plain(detail.merge.state)} · risk ${detail.merge.risk} · ${detail.merge.mode}`, CAP.line) : null,
    hasRun: run != null,
    prompt: run?.prompt && promptText !== ""
      ? { text: promptText, hidden: run.prompt.hidden === true, truncated: run.prompt.truncated === true, note: promptNote(run.prompt.hidden === true, run.prompt.truncated === true) }
      : null,
    checkList: runChecks,
    addedChecks,
    notVerified: run ? run.not_verified.slice(0, LIST_CAP).map((line) => cleanText(line, CAP.line)).filter((line) => line !== "") : null,
    commit: textOrNull(run?.commit, CAP.commit),
    pull,
    plan: run ? planOf(run) : null,
    diff: diffOf(artifacts),
    diffAbsent: textOrNull(artifacts?.diff_absent, 40),
    runTruncated: run ? run.truncated === true || run.checks.length > LIST_CAP || run.not_verified.length > LIST_CAP || rawAddedChecks.length > LIST_CAP : false,
    planned: run
      ? (pull?.head || pull?.url ? [] : ["Pull request URL and head (stale proof)"])
      : ["Prompt and plan", "Check commands, exit codes and durations", "What was not verified"],
  };
}

const CSS = `:root{color-scheme:light dark;--bg:#fff;--fg:#1c1c1e;--mute:#5f6368;--line:#d8d8dc;--chip:#eef0f3;--ok:#146c2e;--bad:#b3261e}
@media (prefers-color-scheme:dark){:root{--bg:#161618;--fg:#ececee;--mute:#a0a4ab;--line:#33353a;--chip:#26282c;--ok:#5fd37f;--bad:#ff8a80}}
body{margin:0;background:var(--bg);color:var(--fg);font:15px/1.5 system-ui,sans-serif}
main{max-width:760px;margin:0 auto;padding:24px 16px 48px}
h1{font-size:22px;margin:0 0 4px;overflow-wrap:anywhere}h2{font-size:15px;margin:28px 0 8px;border-top:1px solid var(--line);padding-top:16px}
p,li,dd{overflow-wrap:anywhere}.mute{color:var(--mute)}ul,ol{padding-left:20px}dl{display:grid;grid-template-columns:max-content 1fr;gap:4px 16px}dt{color:var(--mute)}dd{margin:0}
.chip{display:inline-block;padding:0 8px;border-radius:10px;background:var(--chip);font-size:12px}.ok{color:var(--ok)}.bad{color:var(--bad)}
.banner{border:1px solid var(--bad);border-radius:8px;padding:8px 12px;margin:12px 0}code{font:13px ui-monospace,monospace}`;

/** Human words for each plan step state, matching `PlanSteps` and the exports. */
export const PLAN_STATUS_WORD: Record<RunPageStep["status"], string> = {
  completed: "Done",
  running: "Working",
  pending: "Waiting",
};

/** Summary line for a non-empty plan (`14 steps · all done`, `3 steps · 1 done`). */
export function planSummary(steps: RunPageStep[]): string {
  const done = steps.filter((one) => one.status === "completed").length;
  return `${steps.length} ${steps.length === 1 ? "step" : "steps"} · ${done === steps.length ? "all done" : `${done} done`}`;
}

/** Whether a model carries a non-empty local diff. */
export const hasDiff = (diff: RunPageDiff | null | undefined): diff is RunPageDiff =>
  diff != null && (diff.filesTotal > 0 || diff.files.length > 0);

/** Summary line for a non-empty diff (`2 files · +18 −4`). */
export function diffSummary(diff: RunPageDiff): string {
  return `${diff.filesTotal} ${diff.filesTotal === 1 ? "file" : "files"} · +${diff.added} −${diff.removed}`;
}

const shortDiffBase = (base: string): string =>
  base.length > 12 && /^[0-9a-f]+$/i.test(base) ? base.slice(0, 7).toLowerCase() : base;

/** The optional sections a person chooses (frame `runpage-publish-menu`). The result is always in; every one is on when a
 * caller names no choice, so the page and the comment stay what they were. */
export interface Include { plan: boolean; route: boolean; checks: boolean; findings: boolean; diff: boolean; prompt: boolean }
export const INCLUDE_ALL: Include = { plan: true, route: true, checks: true, findings: true, diff: true, prompt: true };

const li = (html: string) => `<li>${html}</li>`;

const pullText = (pull: RunPagePull | null, e: (text: string) => string): string => {
  if (!pull) return "This task made no pull request.";
  const parts = [pull.number != null ? `#${pull.number}` : null, pull.branch, pull.commit].filter((part): part is string => part != null);
  return parts.length === 0 ? "No pull request details were recorded." : parts.map(e).join(" · ");
};

/** One self-contained page: inline style, no script, no remote resource, no link. Every value is escaped. */
export function runPageHtml(model: RunPageModel, include: Include = INCLUDE_ALL): string {
  const e = escapeHtml;
  const head = model.tone === "fail" ? `<p class="banner bad" role="alert">${e(model.stateWord)}: this run did not pass. Read the checks and the findings before relying on it.</p>` : "";
  const findings = model.findings.length === 0 ? `<p class="mute">No findings.</p>` : `<ul>${model.findings.map((one) => li(`<strong>${e(one.claim)}</strong> <code>${e(one.where)}</code><br><span class="mute">${e(one.who)} · ${e(one.severity)}</span> <span class="chip">${e(one.check)}</span> <span class="chip">${e(one.status)}</span>${one.blocks ? ` <span class="chip bad">Blocks</span>` : ""}`)).join("")}</ul>${model.findingsOmitted > 0 ? `<p class="mute">${model.findingsOmitted} more findings are not listed.</p>` : ""}`;
  const prompt = !include.prompt ? "" : model.prompt
    ? `<h2>Prompt</h2><p>${e(model.prompt.text)}</p><p class="mute">${e(model.prompt.note)}</p>`
    : model.hasRun ? `<h2>Prompt</h2><p class="mute">No prompt was saved for this task.</p>` : "";
  const plan = !include.plan || !model.plan || model.plan.length === 0
    ? ""
    : `<h2>Plan</h2><p class="mute">${e(planSummary(model.plan))}</p><ol>${model.plan.map((one) => li(`${e(one.text)}${one.engine ? ` <span class="mute">${e(one.engine)}</span>` : ""} <span class="chip">${e(PLAN_STATUS_WORD[one.status])}</span>`)).join("")}</ol>`;
  const summary = model.checks ? `<span class="${model.checksFailed ? "bad" : "ok"}">${e(model.checks)}</span>` : "No check result yet.";
  const checkItem = (one: RunPageCheck): string => {
    const facts = [one.exitCode != null ? `exit ${one.exitCode}` : null, one.duration].filter((part): part is string => part != null).map(e).join(" · ");
    return li(`<strong>${e(one.outcome)}</strong> <code>${e(one.command)}</code>${facts === "" ? "" : `<br><span class="mute">${facts}</span>`}<br><span class="mute">Proves: ${e(one.proves)}</span>${one.evidence.map((line) => `<br><span class="mute">${e(line)}</span>`).join("")}${one.commit ? `<br><span class="mute">commit ${e(one.commit)}</span>` : ""}`);
  };
  const addedCheckItem = (one: RunPageAddedCheck): string =>
    li(`<span class="chip">Saved · not run</span> <span class="mute">${e(one.kind)}</span> <code>${e(one.label)}</code><br><span class="mute">Proves: ${e(one.proves)}</span>${one.doesNotProve ? `<br><span class="mute">Does not prove: ${e(one.doesNotProve)}</span>` : ""}`);
  const addedChecksHtml = model.addedChecks.length > 0 ? `<ul>${model.addedChecks.map(addedCheckItem).join("")}</ul>` : "";
  const checks = !include.checks ? "" : model.checkList
    ? `<h2>Checks</h2><p>${summary}</p>${model.checkList.length === 0 ? `<p class="mute">No checks were recorded for this run.</p>` : `<ul>${model.checkList.map(checkItem).join("")}</ul>`}${addedChecksHtml}${model.runTruncated ? `<p class="mute">A list of this run was cut at its cap.</p>` : ""}`
    : `<h2>Checks</h2><p>${summary} <span class="mute">Counts only; individual checks are not recorded here.</span></p>${addedChecksHtml}`;
  const diffItem = (one: RunPageDiffFile): string =>
    li(`<code>${e(one.path)}</code> <span class="chip">${e(one.status)}</span> <span class="mute">+${one.added} −${one.removed}</span>`);
  const diffOmitted = hasDiff(model.diff) ? Math.max(0, model.diff.filesTotal - model.diff.files.length) : 0;
  const diffSection = !include.diff || !hasDiff(model.diff)
    ? ""
    : `<h2>Diff</h2><p class="mute">${e(diffSummary(model.diff))}${model.diff.base ? ` · base <code>${e(shortDiffBase(model.diff.base))}</code>` : ""}</p><ul>${model.diff.files.map(diffItem).join("")}</ul>${diffOmitted > 0 ? `<p class="mute">${diffOmitted} more ${diffOmitted === 1 ? "file is" : "files are"} not listed.</p>` : model.diff.truncated ? `<p class="mute">The diff file list was cut at its cap.</p>` : ""}`;
  const runMeta = model.hasRun
    ? `<h2>Commit and pull request</h2><dl><dt>Commit</dt><dd>${model.commit ? e(model.commit) : "No commit recorded."}</dd><dt>Pull request</dt><dd>${pullText(model.pull, e)}</dd>${model.pull?.url ? `<dt>Address</dt><dd>${e(model.pull.url)}</dd>` : ""}${model.pull?.head ? `<dt>Published head</dt><dd>${e(model.pull.head)}</dd>` : ""}</dl>${model.pull?.head || model.pull?.url ? "" : `<p class="mute">Pull request URL and head were not recorded.</p>`}`
    : "";
  const unavailableLine = model.planned.length > 0
    ? `Not recorded on this page: ${model.planned.map(e).join("; ")}. `
    : "";
  const notVerified = model.notVerified
    ? `<h2>Not verified</h2>${model.notVerified.length === 0 ? `<p class="mute">Nothing was recorded as not verified.</p>` : `<ul>${model.notVerified.map((line) => li(e(line))).join("")}</ul>`}<p class="mute">${unavailableLine}Only confirmed findings block; model reviews are advisory.</p>`
    : `<h2>Not verified</h2><p class="mute">${unavailableLine}Only confirmed findings block; model reviews are advisory.</p>`;
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><meta name="referrer" content="no-referrer">
<title>${e(model.title)} · run page</title><style>${CSS}</style></head><body><main>
<h1>${e(model.title)}</h1>
<p><span class="chip ${model.tone === "ok" ? "ok" : model.tone === "fail" ? "bad" : ""}">${e(model.stateWord)}</span> <span class="mute">Crew ${e(model.crew)} · round ${model.round} · ${e(model.madeAt)}</span></p>
${head}
<p class="mute">This page is a snapshot made on the device that ran the crew, on ${e(model.generatedAt)}. It does not update, and nothing was uploaded.</p>
<h2>Brief</h2><p>${e(model.purpose)}</p>
<dl><dt>Files</dt><dd>${model.files.length === 0 ? "None" : e(model.files.join(", "))}</dd><dt>Budget</dt><dd>${e(model.budget)}</dd>${include.route ? `<dt>Route</dt><dd>${model.route ? e(model.route) : "Not routed yet"}</dd>` : ""}</dl>
${prompt}
${plan}
${checks}
${include.findings ? `<h2>Findings</h2>${findings}` : ""}
${diffSection}
${model.gates.length > 0 ? `<h2>Gates</h2><ul>${model.gates.map((gate) => li(e(gate))).join("")}</ul>` : ""}
${model.merge ? `<h2>Merge</h2><p>${e(model.merge)}</p>` : ""}
${runMeta}
${notVerified}
</main></body></html>
`;
}

/** The pull request comment: a short summary in Markdown, at most `RUN_COMMENT_CAP` characters. It is never posted by Orbyn.
 * `savedOnDevice` adds the one line that says a file was saved, and never the path it was saved to. */
export function runPageMarkdown(model: RunPageModel, pull: number | null, savedOnDevice = false, include: Include = INCLUDE_ALL): string {
  const m = escapeMd;
  const runHead: string[] = [];
  if (model.hasRun) {
    if (model.prompt && include.prompt) {
      runHead.push(`Prompt: ${m(model.prompt.text)}`);
      runHead.push(`_${m(model.prompt.note)}_`);
    }
    if (include.plan && model.plan && model.plan.length > 0) {
      runHead.push(`Plan: ${m(planSummary(model.plan))}`);
      for (const [at, one] of model.plan.entries()) {
        const meta = [one.engine ? m(one.engine) : null, m(PLAN_STATUS_WORD[one.status])].filter(Boolean).join(" · ");
        runHead.push(`${at + 1}. ${m(one.text)} (${meta})`);
      }
    }
    if (include.checks) {
      runHead.push(model.checks ? `Checks: ${m(model.checks)}` : "Checks:");
      for (const one of model.checkList ?? []) {
        const facts = [one.outcome, one.exitCode != null ? `exit ${one.exitCode}` : null, one.duration].filter((part): part is string => part != null).map(m).join(" · ");
        runHead.push(`- ${facts}: ${m(one.command)}${one.proves ? ` — Proves: ${m(one.proves)}` : ""}${one.commit ? ` (commit ${m(one.commit)})` : ""}`);
      }
      for (const one of model.addedChecks) {
        runHead.push(`- Saved · not run (${m(one.kind)}): ${m(one.label)} — Proves: ${m(one.proves)}`);
      }
      if (!model.checkList || model.checkList.length === 0) runHead.push("- No checks were recorded for this run.");
    }
    runHead.push(model.notVerified && model.notVerified.length > 0 ? `Not verified: ${model.notVerified.map(m).join("; ")}` : "Not verified: nothing recorded.");
    if (model.commit) runHead.push(`Commit: ${m(model.commit)}`);
    if (model.pull) {
      const parts = [model.pull.number != null ? `#${model.pull.number}` : null, model.pull.branch ? m(model.pull.branch) : null, model.pull.commit ? m(model.pull.commit) : null].filter((part): part is string => part != null);
      runHead.push(`Pull request: ${parts.length > 0 ? parts.join(" · ") : "recorded, with no number, branch or commit yet."}`);
    } else {
      runHead.push("Pull request: none made by this task.");
    }
    if (model.runTruncated) runHead.push("_A list was cut at its cap._");
  }
  const diffLines: string[] = [];
  if (include.diff && hasDiff(model.diff)) {
    const d = model.diff;
    diffLines.push(`Diff: ${m(diffSummary(d))}${d.base ? ` (base ${m(shortDiffBase(d.base))})` : ""}`);
    for (const one of d.files) {
      diffLines.push(`- ${m(one.path)} (${m(one.status)}, ${m(`+${one.added} −${one.removed}`)})`);
    }
    const omitted = Math.max(0, d.filesTotal - d.files.length);
    if (omitted > 0) diffLines.push(`- …and ${omitted} more ${omitted === 1 ? "file" : "files"}`);
    else if (d.truncated) diffLines.push("_The diff file list was cut at its cap._");
  }
  const count = !include.findings ? "" : `Findings: ${model.findings.length + model.findingsOmitted} (${model.confirmed} confirmed)`;
  const head = [
    `### Crew run${pull != null ? ` for #${pull}` : ""}: ${m(model.title)}`,
    `Result: **${model.stateWord}** · round ${model.round} · ${m(model.madeAt)}`,
    ...(model.hasRun ? runHead : model.checks && include.checks ? [`Checks: ${m(model.checks)}`] : []),
    ...(model.route && include.route ? [`Route: ${m(model.route)}`] : []),
    ...diffLines,
  ];
  const plannedSummary = model.planned.length > 0 ? ` Not on this summary yet: ${m(model.planned.join("; "))}.` : "";
  const foot = ["", `_Made on the device that ran the crew.${plannedSummary} Nothing was uploaded._`, ...(savedOnDevice ? [SAVED_ON_DEVICE] : [])];
  const listed = include.findings ? model.findings.length + model.findingsOmitted : 0;
  /** The line that says how much of the list the cap left out. */
  const omittedLine = (shown: number) => `- …and ${listed - shown} more findings`;
  const footLen = foot.join("\n").length;
  // The footer, the notice that findings were left out and the count of findings are each measured before the body is fitted:
  // a long prompt or one run's checks bounds the body, and none of those three can be pushed off by it. The notice's room is
  // its longest form, so whichever count it ends up naming still fits.
  const noticeRoom = listed > 0 ? omittedLine(0).length + 1 : 0;
  const budget = RUN_COMMENT_CAP - footLen - 1;
  const body = [...fitLines(head, budget - noticeRoom - count.length - 2), ...(include.findings ? [count] : []), ""];
  let size = body.join("\n").length;
  const rows: string[] = [];
  for (const one of include.findings ? model.findings : []) {
    const line = `- ${m(one.claim)} (${m(one.where)}, ${m(one.check)}, ${m(one.status)}${one.blocks ? ", blocks" : ""})`;
    // Room stays for the notice, so a list cut by the cap always says how much it left out.
    if (size + line.length + 1 + noticeRoom > budget) break;
    rows.push(line);
    size += line.length + 1;
  }
  if (rows.length < listed) rows.push(omittedLine(rows.length));
  return [...body, ...rows, ...foot].join("\n");
}

/** The leading lines that fit in `room`, joined by newlines: whole lines while they fit, and the first line clipped when even
 * it does not, so the footer measured after them is always drawn. */
function fitLines(lines: string[], room: number): string[] {
  const kept = [...lines];
  while (kept.length > 1 && kept.join("\n").length > room) kept.pop();
  const first = kept[0] ?? "";
  return first.length > room ? [first.slice(0, Math.max(0, room))] : kept;
}
