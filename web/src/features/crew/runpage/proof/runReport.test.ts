// @vitest-environment node
import { readFileSync } from "node:fs";
import Ajv from "ajv";
import { expect, it } from "vitest";
import { taskArtifacts } from "../../flow/live/fixture";
import { PROOF_HEAD, PROOF_NOW, runPage, runningRunPage, taskDetail, withProof } from "../fixture";
import { DEFAULT_CHOICES } from "../publishChoices";
import { cleanText, fileNameOf, INCLUDE_ALL, RUN_COMMENT_CAP, runPageHtml, runPageMarkdown, runPageModel, WITHHELD } from "../runExport";
import { reportTitle, runPageJson, runReportSummary } from "./runReport";

const now = "2026-11-08T09:00:00Z";
const validate = new Ajv().compile(JSON.parse(readFileSync("../docs/crew/run-page.schema.json", "utf8")));
const passed = runPage({ checks: [runPage().checks[0]!] });

function oneCheck() {
  const detail = taskDetail();
  detail.row.cells = [{ stage: "checks", state: "done", passed: 1, of: 1 }];
  return detail;
}

it("validates every combination of selected sections and keeps the prompt opt-in", () => {
  const model = runPageModel(oneCheck(), now, { ...passed, plan: [{ engine: "test", step: "One", status: "completed" }] }, taskArtifacts({ checks: [], finished: true }));
  const keys = Object.keys(INCLUDE_ALL) as (keyof typeof INCLUDE_ALL)[];
  for (let mask = 0; mask < 2 ** keys.length; mask++) {
    const selected = { ...DEFAULT_CHOICES };
    keys.forEach((key, i) => { selected[key] = Boolean(mask & (1 << i)); });
    const report = JSON.parse(runPageJson(model, selected));
    expect(validate(report), JSON.stringify(validate.errors)).toBe(true);
    for (const key of keys) expect(Object.hasOwn(report, key)).toBe(selected[key]);
  }
  const report = JSON.parse(runPageJson(model, DEFAULT_CHOICES));
  expect(report).toMatchObject({ version: 1, owner: "lead", commit: "a41c9e2", outcome: "Passed" });
  expect(report).not.toHaveProperty("prompt");
  expect(validate({ ...report, version: 2 })).toBe(false);
  expect(validate({ ...report, unlisted: true })).toBe(false);
});

it("keeps saved task evidence separate from later proof and current heads", () => {
  const run = withProof(PROOF_HEAD, true, { checks: passed.checks });
  const model = runPageModel(taskDetail(), now, run, undefined, PROOF_NOW);
  expect(runReportSummary(model)).toMatchObject({ outcome: "Historical", commit: "a41c9e2", proofHead: PROOF_HEAD, currentHead: PROOF_NOW });
  const report = JSON.parse(runPageJson(model, INCLUDE_ALL));
  expect(report.checks).toHaveLength(1);
  expect(report.checks[0].commit).toBe("a41c9e2");
  expect(validate(report)).toBe(true);
});

it("does not promote failed, skipped, withheld, mismatched or incomplete check records to a pass", () => {
  for (const run of [runPage(), runningRunPage(), { ...passed, truncated: true }, { ...passed, checks: [] },
    ...[{ outcome: "skipped" }, { outcome: "unknown" }, { exit_code: 2 }, { commit: PROOF_NOW }]
      .map((change) => ({ ...passed, checks: [{ ...passed.checks[0]!, ...change }] }))]) {
    const report = JSON.parse(runPageJson(runPageModel(oneCheck(), now, run), DEFAULT_CHOICES));
    expect(report.outcome).toBe("Needs review");
    expect(validate(report)).toBe(true);
  }
});

it("exports only the cleaned report fields, with no guessed verification or hidden command", () => {
  const detail = taskDetail();
  detail.row.owner = "/Users/example/private";
  const run = runningRunPage({ prompt: { hidden: true, text: "token=private", truncated: false },
    checks: [{ ...passed.checks[0]!, label: "private command", proves: "private proof" }] });
  const text = runPageJson(runPageModel(detail, now, run), INCLUDE_ALL);
  expect(text).not.toMatch(/private|\/Users|signed_at|verifiedAt/);
  expect(JSON.parse(text).checks[0].command).toBe(WITHHELD);
  const absent = JSON.parse(runPageJson(runPageModel(detail, now), DEFAULT_CHOICES));
  expect(absent.checks).toBeNull();
  expect(absent.outcome).toBe("Needs review");
  expect(validate(absent)).toBe(true);
});

it("discards mismatched task and crew reads before building any report", () => {
  const run = { ...passed, task: "other", prompt: { text: "private", hidden: false, truncated: false } };
  const model = runPageModel(taskDetail(), now, run, taskArtifacts({ crew: "other" }));
  expect(JSON.parse(runPageJson(model, INCLUDE_ALL))).toMatchObject({
    outcome: "Needs review", checks: null, diff: null, prompt: null, commit: null,
  });
});

it("ignores older attempts but rejects conflicting counts and proof", () => {
  const model = runPageModel(oneCheck(), now, passed, taskArtifacts({ finished: true }));
  expect(runReportSummary(model).outcome).toBe("Passed");
  expect(runReportSummary(runPageModel(taskDetail(), now, passed)).outcome).toBe("Needs review");
  const rejected = withProof(PROOF_HEAD, false, { checks: passed.checks });
  expect(runReportSummary(runPageModel(oneCheck(), now, rejected)).outcome).toBe("Needs review");
});

it("rejects divergent full check revisions sharing the same short prefix", () => {
  const run = withProof(PROOF_HEAD, true, { checks: passed.checks });
  const other = PROOF_HEAD.slice(0, 7) + "1".repeat(33);
  const changed = { ...passed.checks[0]!, commit: other };
  expect(runReportSummary(runPageModel(oneCheck(), now, { ...run, checks: [changed] })).outcome).toBe("Needs review");
  run.pull!.proof!.checks = [changed];
  expect(runReportSummary(runPageModel(oneCheck(), now, run)).outcome).toBe("Needs review");
});

it("rejects discarded proof, hidden failed checks and cut page receipts", () => {
  const run = withProof(PROOF_HEAD, true, { checks: passed.checks });
  const proof = run.pull!.proof!;
  expect(runReportSummary(runPageModel(oneCheck(), now, run)).outcome).toBe("Passed");
  proof.head = "invalid";
  expect(runReportSummary(runPageModel(oneCheck(), now, run)).outcome).toBe("Needs review");
  proof.head = PROOF_HEAD;
  proof.checks = [...Array(50).fill(passed.checks[0]), runPage().checks[1]!];
  const cut = runPageModel(oneCheck(), now, run);
  expect(JSON.parse(runPageJson(cut, DEFAULT_CHOICES))).toMatchObject({ outcome: "Needs review", truncated: true });
  proof.checks = [{ ...passed.checks[0]!, page: { kind: "preview", first_errors: [], console_errors: 0, truncated: true } }];
  expect(runReportSummary(runPageModel(oneCheck(), now, run)).outcome).toBe("Needs review");
});

it("scrubs spaced credentials and quoted Windows paths before serialization", () => {
  const detail = oneCheck();
  detail.row.name = String.raw`authorization: Bearer private-auth token = sensitive-value "C:\Users\Hidden Name\project"`;
  expect(runPageJson(runPageModel(detail, now, passed), INCLUDE_ALL)).not.toMatch(/private-auth|sensitive-value|Users|Hidden Name|project/);
});

it("removes full quoted paths, JSON credentials and Basic auth without masking prose", () => {
  const text = `"/Users/test/Private Folder/last.txt" '/home/test/my file' {"token": "json value"} Authorization: Basic example-value`;
  const cleaned = cleanText(text, 500);
  expect(cleaned).not.toMatch(/Users|Private|Folder|last|home|my file|json|value|example/);
  expect(cleaned.match(/\[path hidden\]/g)).toHaveLength(2);
  expect(cleaned.match(/\[hidden\]/g)).toHaveLength(2);
  expect(cleanText("clientApiKey=example encryptionKey=example", 500)).toBe("clientApiKey=[hidden] encryptionKey=[hidden]");
  const prose = "keyboard: available, monkey: visible. keyboard=working monkey=happy";
  expect(cleanText(prose, 500)).toBe(prose);
});

it("keeps revision references and gaps ahead of optional text in both human reports", () => {
  const detail = taskDetail();
  detail.row.owner = "Reviewer <img> @mention token=sampleSecret";
  const run = withProof(PROOF_HEAD, true, {
    prompt: { text: "sensitivePrompt", hidden: false, truncated: false },
    not_verified: ["Keyboard navigation /Users/sampleUser/project", ...Array<string>(40).fill("x".repeat(300))],
  });
  const model = runPageModel(detail, now, run, undefined, PROOF_NOW);
  const choices = { ...DEFAULT_CHOICES, checks: false, findings: false, route: false };
  const html = runPageHtml(model, choices);
  const md = runPageMarkdown(model, 142, true, choices);
  for (const text of [html, md]) {
    for (const fact of ["Historical", "Reviewer", "a41c9e2", PROOF_HEAD, PROOF_NOW, "Keyboard navigation"]) {
      expect(text).toContain(fact);
    }
    expect(text).not.toMatch(/sensitivePrompt|sampleSecret|sampleUser|<img>|pnpm lint|Sonnet|next accepts|forge\.example/);
  }
  expect(html).toContain("&lt;img&gt;");
  expect(md).not.toContain("@mention");
  expect(md).toContain("More details omitted");
  expect(md.length).toBeLessThanOrEqual(RUN_COMMENT_CAP);
});

it("does not label count-only or incomplete evidence as passed in a saved page or comment", () => {
  for (const run of [undefined, runPage(), { ...passed, truncated: true }]) {
    const model = runPageModel(oneCheck(), now, run);
    expect(runPageHtml(model)).toContain(">Needs review</span>");
    expect(runPageMarkdown(model, null)).toContain("Result: **Needs review**");
  }
});

it.each([true, false])("keeps the prompt out of report titles, bodies and filenames with a run %s", (hasRun) => {
  const marker = "PrivateMarker";
  const detail = taskDetail();
  detail.row.name = detail.brief.purpose = marker;
  const run = hasRun ? runPage({ prompt: { text: marker, hidden: false, truncated: false } }) : undefined;
  const model = runPageModel(detail, now, run);
  const outputs = (include: typeof INCLUDE_ALL) => [
    runPageHtml(model, include), runPageMarkdown(model, null, false, include),
    runPageJson(model, include), fileNameOf(reportTitle(model, include)),
  ];
  for (const output of outputs(DEFAULT_CHOICES)) expect(output).not.toMatch(/privatemarker/i);
  for (const output of outputs(INCLUDE_ALL)) expect(output).toMatch(/privatemarker/i);
  expect(runPageHtml(model, INCLUDE_ALL)).not.toContain(`<h2>Brief</h2><p>${marker}</p>`);
});
