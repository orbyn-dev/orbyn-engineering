// @vitest-environment node
import { describe, expect, it, vi, afterEach } from "vitest";
import type { FlowRunCheck } from "../../../generated/FlowRunCheck";
import { emptyTaskArtifacts, taskArtifacts } from "../flow/live/fixture";
import { HOSTILE, runPage, runningRunPage, taskDetail } from "./fixture";
import { DEFAULT_CHOICES, sizesOf } from "./publishChoices";
import { INCLUDE_ALL, RUN_COMMENT_CAP, SAVED_ON_DEVICE, WITHHELD, cleanText, fileNameOf, runPageHtml, runPageMarkdown, runPageModel } from "./runExport";

const NOW = "2026-11-07T15:03:00Z";
afterEach(() => vi.restoreAllMocks());

describe("cleanText", () => {
  it("masks key-shaped words and key=value pairs", () => {
    const out = cleanText("use ghp_abcdefghijklmnopqrstuvwxyz0123456789 and token=hunter2value or Bearer abcdefghijklmnop1234 ok", 500);
    expect(out).not.toMatch(/ghp_|hunter2|abcdefghijklmnop1234/);
    expect(out).toContain("use");
    expect(out).toContain("ok");
  });
  it("keeps a repo-relative path and hides a machine path", () => {
    expect(cleanText("src/a.ts", 100)).toBe("src/a.ts");
    for (const bad of ["/Users/anhdang/repo/a.ts", "C:\\Users\\bob\\a.ts", "see /home/bob/work/a.ts now", "~/work/a.ts"]) {
      const out = cleanText(bad, 100);
      expect(out).not.toMatch(/anhdang|bob|Users|home\//);
    }
  });
  it("caps the length, drops control and bidi characters and folds newlines", () => {
    const out = cleanText(`a\u202Eb\u0000c\nd\r\ne${"x".repeat(900)}`, 40);
    expect(out.length).toBeLessThanOrEqual(40);
    for (const bad of ["\u202E", "\u0000", "\n", "\r"]) expect(out.includes(bad)).toBe(false);
    expect(out.endsWith("…")).toBe(true);
  });
});

describe("fileNameOf", () => {
  it("is a safe name from sanitized text", () => {
    expect(fileNameOf("Use next in the auth redirect")).toBe("use-next-in-the-auth-redirect-run.html");
    expect(fileNameOf("../../etc/passwd\u0000")).toBe("etc-passwd-run.html");
    expect(fileNameOf("???")).toBe("crew-run.html");
    expect(fileNameOf("a".repeat(300)).length).toBeLessThanOrEqual(60);
    expect(fileNameOf("CON:*?<>|\"")).not.toMatch(/[\\/:*?"<>|]/);
  });
});

describe("the model with a run read", () => {
  const model = runPageModel(taskDetail(), NOW, runPage());
  it("fills the prompt, checks, not-verified lines, commit and pull request instead of Planned", () => {
    expect(model.hasRun).toBe(true);
    expect(model.prompt?.text).toBe("Return people to the page they came from. Add tests.");
    // The failing check leads (frame `runpage-failed`), so the order is the page's, not the read's.
    expect(model.checkList?.map((one) => one.command)).toEqual(["pnpm test auth", "pnpm lint"]);
    expect(model.checkList?.[0]).toMatchObject({ outcome: "fail", exitCode: 1, duration: "22 s", proves: "next=//evil.com is rejected." });
    expect(model.checkList?.[1]).toMatchObject({ outcome: "pass", exitCode: 0, duration: "4 s", proves: "The changed files follow the style rules.", commit: "a41c9e2" });
    expect(model.notVerified).toEqual(["The mobile app’s redirect: no check covers it."]);
    expect(model.commit).toBe("a41c9e2");
    expect(model.pull).toEqual({ number: 142, branch: "crew/task-redirect", commit: "a41c9e2", head: null, url: null, proof: null });
    expect(model.planned).not.toContain("Prompt and plan");
    expect(model.planned).not.toContain("Check commands, exit codes and durations");
    expect(model.planned).not.toContain("What was not verified");
    expect(model.planned).not.toContain("Plan");
    expect(model.planned.join(" ")).toMatch(/URL/);
    expect(model.planned).not.toContain("Signed proof and verify");
  });

  it("keeps today's Planned marks when there is no run read", () => {
    const plain = runPageModel(taskDetail(), NOW);
    expect(plain.hasRun).toBe(false);
    expect(plain.prompt).toBeNull();
    expect(plain.checkList).toBeNull();
    expect(plain.notVerified).toBeNull();
    expect(plain.commit).toBeNull();
    expect(plain.pull).toBeNull();
    expect(plain.planned).toEqual(["Prompt and plan", "Check commands, exit codes and durations", "What was not verified"]);
  });

  it("says why a value was hidden or the brief was cut, the notes the frames use", () => {
    expect(runPageModel(taskDetail(), NOW, runPage({ prompt: { text: "Use [hidden: key] to sign in.", hidden: true, truncated: false } })).prompt?.note)
      .toBe("Your words. A value was hidden because it looked like a key.");
    expect(runPageModel(taskDetail(), NOW, runPage({ prompt: { text: "A long brief…", hidden: false, truncated: true } })).prompt?.note)
      .toBe("Your words. The brief was cut at this page’s length.");
    expect(runPageModel(taskDetail(), NOW, runPage({ prompt: { text: "Both.", hidden: true, truncated: true } })).prompt?.note)
      .toMatch(/hidden.*cut/);
  });
});

describe("the order the checks are drawn in", () => {
  const one = (label: string, outcome: string): FlowRunCheck => ({ label, outcome, duration_ms: 0, proves: "", commit: "a41c9e2" });
  const order = (checks: FlowRunCheck[]) => runPageModel(taskDetail(), NOW, runPage({ checks })).checkList!.map((check) => `${check.outcome}:${check.command}`);

  it("leads with the checks that broke, then keeps the read's own order", () => {
    // Frame `runpage-failed`: the failing check is first in Checks, so a failed run never makes a reader scroll for it.
    expect(order([one("a", "pass"), one("b", "skipped"), one("c", "error"), one("d", "fail")]))
      .toEqual(["error:c", "fail:d", "pass:a", "skipped:b"]);
  });

  it("leaves a run that broke nothing in the read's own order", () => {
    expect(order([one("a", "pass"), one("b", "skipped"), one("c", "pass")])).toEqual(["pass:a", "skipped:b", "pass:c"]);
  });

  it("draws that order in the saved page and in the PR comment too", () => {
    const model = runPageModel(taskDetail(), NOW, runPage());
    const html = runPageHtml(model);
    expect(html.indexOf("pnpm test auth")).toBeLessThan(html.indexOf("pnpm lint"));
    const md = runPageMarkdown(model, 142);
    expect(md.indexOf("pnpm test auth")).toBeLessThan(md.indexOf("pnpm lint"));
  });
});

describe("the PR comment once a file was saved", () => {
  const model = runPageModel(taskDetail(), NOW, runPage());
  it("says the run page was saved on this device, and never the path", () => {
    // Frame `runpage-publish-menu`: the comment carries no local path; it says the page was saved on this device.
    expect(runPageMarkdown(model, 142)).not.toContain(SAVED_ON_DEVICE);
    const saved = runPageMarkdown(model, 142, true);
    expect(saved.endsWith(SAVED_ON_DEVICE)).toBe(true);
    expect(saved).not.toMatch(/[A-Za-z]:\\|\/Users\/|~\/|\/home\/|\/tmp\//);
  });

  it("keeps the comment inside its cap with the line added", () => {
    expect(runPageMarkdown(model, 142, true).length).toBeLessThanOrEqual(RUN_COMMENT_CAP);
  });

  it("keeps the saved line at the end when the head alone would fill the cap", () => {
    // A permitted 2000-character prompt plus one run's checks fills the cap before a single finding is added.
    const checks: FlowRunCheck[] = Array.from({ length: 50 }, (_unused, at) => ({
      label: `pnpm check ${at}`, outcome: "pass", exit_code: 0, duration_ms: 1000, proves: "y".repeat(280), commit: "a41c9e2",
    }));
    const long = runPageModel(taskDetail(), NOW, runPage({ prompt: { text: "x".repeat(2000), hidden: false, truncated: false }, checks }));
    const md = runPageMarkdown(long, 142, true);
    // The footer is measured first and the body is bounded to what it leaves, so the saved line is never cut off.
    expect(md.length).toBeLessThanOrEqual(RUN_COMMENT_CAP);
    expect(md.endsWith(SAVED_ON_DEVICE)).toBe(true);
    expect(md).toContain("Made on the device that ran the crew");
    // The count of findings is kept too, so a bounded body never stops before saying how many there were.
    expect(md).toContain("Findings: 2 (1 confirmed)");
  });

  it("keeps the count of findings, and the notice that some were left out, when the body is bounded", () => {
    // Forty long findings behind a 2000-character prompt: the cap runs out mid-list, and the reader must still be told how many
    // were left out and how many there were, not be handed a body that silently stops.
    const many = Array.from({ length: 40 }, (_unused, at) => ({
      id: `f${at}`, lane: "code", round: 1, severity: "low", path: "auth/redirect.ts", line: at,
      claim: "z".repeat(200), evidence: "", check: "unconfirmed", status: "open", blocks: false,
    }));
    const long = runPageModel(taskDetail({ findings: many }), NOW, runPage({ prompt: { text: "x".repeat(2000), hidden: false, truncated: false } }));
    const md = runPageMarkdown(long, 142, true);
    expect(md.length).toBeLessThanOrEqual(RUN_COMMENT_CAP);
    expect(md).toContain(`Findings: ${many.length} (0 confirmed)`);
    expect(md.endsWith(SAVED_ON_DEVICE)).toBe(true);
    // The list is cut, so the notice has to say how many rows it did not draw: the drawn rows plus that count are all of them.
    const drawn = md.split("\n").filter((line) => line.startsWith(`- ${"z".repeat(10)}`)).length;
    const notice = /^- …and (\d+) more findings$/m.exec(md);
    expect(notice).not.toBeNull();
    expect(drawn).toBeGreaterThan(0);
    expect(drawn + Number(notice![1])).toBe(many.length);
  });
});

describe("a page check's evidence in the saved page", () => {
  it("carries the evidence lines escaped, and none for a check without detail", () => {
    const run = runPage({
      checks: [
        { label: "preview: login", outcome: "fail", duration_ms: 1000, proves: "Loads.", commit: "a41c9e2", kind: "preview", page: { kind: "preview", status: 200, console_errors: 1, first_errors: ["<b>boom</b>"], truncated: false } },
        { label: "pnpm lint", outcome: "pass", exit_code: 0, duration_ms: 1000, proves: "Style.", commit: "a41c9e2" },
      ],
    });
    const model = runPageModel(taskDetail(), "2026-12-01T10:00:00Z", run);
    expect(model.checkList?.[0]?.evidence).toEqual(["The page answered 200.", "1 console error.", "Console: <b>boom</b>"]);
    expect(model.checkList?.[1]?.evidence).toEqual([]);
    const html = runPageHtml(model);
    expect(html).toContain("The page answered 200.");
    expect(html).toContain("Console: &lt;b&gt;boom&lt;/b&gt;");
    expect(html).not.toContain("<b>boom</b>");
  });
});

describe("a check the read withheld", () => {
  it("says so for a task that is not final, never blank", () => {
    const model = runPageModel(taskDetail(), NOW, runningRunPage());
    expect(model.checkList).toHaveLength(2);
    for (const check of model.checkList!) {
      expect(check.withheld).toBe(true);
      expect(check.command).toBe(WITHHELD);
      expect(check.proves).toBe(WITHHELD);
      expect(check.outcome).toBeTruthy();
      expect(check.exitCode).not.toBeNull();
      expect(check.duration).toBeTruthy();
    }
  });

  it("uses finished as the signal, so an older service that still sends a running check's text is not shown", () => {
    const model = runPageModel(taskDetail(), NOW, runningRunPage({
      checks: [{ label: "pnpm test auth", outcome: "fail", exit_code: 1, duration_ms: 22000, proves: "next=//evil.com is rejected.", commit: "a41c9e2" }],
    }));
    expect(model.checkList![0]!.withheld).toBe(true);
    expect(model.checkList![0]!.command).toBe(WITHHELD);
    expect(model.checkList![0]!.proves).toBe(WITHHELD);
    expect(runPageHtml(runPageModel(taskDetail(), NOW, runningRunPage({ checks: [
      { label: "pnpm test auth", outcome: "fail", exit_code: 1, duration_ms: 22000, proves: "next=//evil.com is rejected.", commit: "a41c9e2" },
    ] })))).not.toContain("pnpm test auth");
  });

  it("shows the texts of a final task", () => {
    const model = runPageModel(taskDetail(), NOW, runPage());
    expect(model.checkList!.every((one) => !one.withheld)).toBe(true);
    expect(model.checkList![0]!.command).toBe("pnpm test auth");
  });

  it("tolerates empty strings in a final read without inventing a value", () => {
    const model = runPageModel(taskDetail(), NOW, runPage({ checks: [{ label: "", outcome: "pass", exit_code: null, duration_ms: 0, proves: "", commit: "" }] }));
    expect(model.checkList![0]!.command).toBe("Not recorded.");
    expect(model.checkList![0]!.proves).toBe("Not recorded.");
    expect(model.checkList![0]!.commit).toBeNull();
  });
});

describe("the static page with a run read", () => {
  const html = runPageHtml(runPageModel(taskDetail(), NOW, runPage()));
  it("carries the prompt, each check, what was not verified, the commit and the pull request", () => {
    for (const text of ["Return people to the page they came from. Add tests.", "pnpm lint", "pnpm test auth", "exit 0", "4 s", "The changed files follow the style rules.", "The mobile app’s redirect: no check covers it.", "a41c9e2", "#142", "crew/task-redirect"]) {
      expect(html).toContain(text);
    }
    expect(html).not.toContain("Counts only; the commands are Planned.");
    expect(html).not.toContain("Planned");
    expect(html).toContain("Not recorded on this page: Pull request URL and head (stale proof).");
  });
  it("keeps a hostile check command and proves line inert text", () => {
    const hostile = runPageHtml(runPageModel(taskDetail(), NOW, runPage({
      checks: [{ label: `<script>alert(9)</script> ${HOSTILE}`, outcome: "pass", exit_code: 0, duration_ms: 1, proves: `<img src=x onerror=alert(8)>`, commit: "a41c9e2" }],
    })));
    expect(hostile).not.toMatch(/<script/i);
    expect(hostile).not.toMatch(/<img/i);
    expect(hostile).toContain("&lt;script&gt;alert(9)&lt;/script&gt;");
    expect(hostile).toContain("&lt;img src=x onerror=alert(8)&gt;");
    expect(hostile).toContain("default-src 'none'");
  });
  it("says a withheld check is withheld, not blank", () => {
    expect(runPageHtml(runPageModel(taskDetail(), NOW, runningRunPage()))).toContain(WITHHELD);
  });
  it("says a value was hidden and the brief was cut, as the frames do", () => {
    const noted = runPageHtml(runPageModel(taskDetail(), NOW, runPage({ prompt: { text: "A short brief.", hidden: true, truncated: true } })));
    expect(noted).toContain("A value was hidden because it looked like a key");
    expect(noted).toContain("cut at this page’s length");
  });
});

describe("the PR comment with a run read", () => {
  const model = runPageModel(taskDetail(), NOW, runPage());
  const md = runPageMarkdown(model, 142);
  it("carries the prompt, the checks, what was not verified, the commit and the pull request", () => {
    for (const text of ["Return people to the page they came from. Add tests.", "pnpm lint", "pnpm test auth", "pass", "fail", "exit 0", "4 s", "The changed files follow the style rules.", "The mobile app’s redirect", "a41c9e2", "#142", "crew/task\\-redirect"]) {
      expect(md).toContain(text);
    }
  });
  it("escapes a hostile command and proves line instead of starting a link, mention or HTML", () => {
    const hostile = runPageMarkdown(runPageModel(taskDetail(), NOW, runPage({
      checks: [{ label: `<script>alert(9)</script> @octocat [x](https://evil.example)`, outcome: "pass", exit_code: 0, duration_ms: 1, proves: "#123 www.evil.example", commit: "a41c9e2" }],
    })), null);
    expect(hostile).not.toMatch(/(^|[^\\])</);
    expect(hostile).not.toMatch(/@octocat/);
    expect(hostile).not.toContain("](");
    expect(hostile).not.toMatch(/https?:\/\//);
    expect(hostile).not.toMatch(/#123/);
    expect(hostile).not.toMatch(/www\./);
  });
  it("says a withheld check is withheld, not blank", () => {
    expect(runPageMarkdown(runPageModel(taskDetail(), NOW, runningRunPage()), null)).toContain(WITHHELD);
  });
});

describe("the static page", () => {
  const html = runPageHtml(runPageModel(taskDetail({ row: { ...taskDetail().row, name: HOSTILE }, brief: { purpose: `${HOSTILE} key=sk-abcdefghijklmnopqrstuvwx1234`, files: ["/Users/anhdang/x"], budget_turns: 1, budget_minutes: 1 } }), NOW));
  it("has no script, no remote resource and no active element", () => {
    expect(html.startsWith("<!doctype html>")).toBe(true);
    const tags = [...html.matchAll(/<\/?([a-z0-9]+)([^>]*)>/gi)];
    const allowed = new Set(["html", "head", "meta", "title", "style", "body", "main", "h1", "h2", "p", "span", "dl", "dt", "dd", "ul", "ol", "li", "strong", "code", "br"]);
    for (const [, name, attrs] of tags) {
      expect(allowed.has(name!.toLowerCase())).toBe(true);
      expect(attrs).not.toMatch(/\son\w+=|javascript:|src=|href=|url\(/i);
    }
    expect(html).not.toMatch(/<[^>]*\sstyle=/i);
    expect(html).not.toMatch(/@import|<\/?script/i);
    expect(html).toContain("default-src 'none'");
    expect(html).not.toMatch(/https?:\/\/[^\s<]*\.(js|css|png)/);
  });
  it("escapes the hostile text as text", () => {
    expect(html).toContain("&lt;img src=x onerror=alert(1)&gt;");
    expect(html).toContain("&lt;script&gt;");
    expect(html).not.toMatch(/sk-abcdefghij|anhdang/);
  });
  it("says what is not recorded and makes up no value for it, without Planned", () => {
    expect(html).not.toContain("Planned");
    expect(html).toContain("Counts only; individual checks are not recorded here.");
    expect(html).toContain("Not recorded on this page:");
    expect(html).toMatch(/not verified|Not verified/);
    expect(html).not.toMatch(/7F3A|orbyn\.dev\/crew-result/);
    expect(html).toContain("snapshot");
  });
  it("shows the counts, route, findings and the state", () => {
    const plain = runPageHtml(runPageModel(taskDetail(), NOW));
    for (const word of ["3 of 3", "Sonnet 5.5", "next accepts //host as a path", "auth/redirect.ts:18", "Needs review"]) expect(plain).toContain(word);
  });
  it("says a failed run failed first", () => {
    const failed = runPageHtml(runPageModel(taskDetail({ row: { ...taskDetail().row, state: "failed", cells: [{ stage: "checks", state: "failed", passed: 2, of: 3 }] } }), NOW));
    expect(failed.indexOf("Failed")).toBeGreaterThan(-1);
    expect(failed.indexOf("Failed")).toBeLessThan(failed.indexOf("Findings"));
  });
});

describe("the PR comment", () => {
  const model = runPageModel(taskDetail({ row: { ...taskDetail().row, name: HOSTILE }, brief: { purpose: `${HOSTILE} password=swordfish99`, files: [], budget_turns: 1, budget_minutes: 1 } }), NOW);
  const md = runPageMarkdown(model, 142);
  it("neutralises markdown, html, links, mentions and references", () => {
    expect(md).not.toMatch(/(^|[^\\])</);
    expect(md).not.toContain("](");
    expect(md).not.toMatch(/@octocat/);
    expect(md).not.toMatch(/https?:\/\//);
    expect(md).not.toMatch(/www\./);
    expect(md).not.toMatch(/#123/);
    expect(md).not.toContain("swordfish99");
  });
  it("names the pull request without a local path and says nothing was posted", () => {
    expect(md).toContain("#142");
    expect(md).not.toMatch(/\/Users\/|file:/);
  });
  it("stays under the cap however many findings there are", () => {
    const many = Array.from({ length: 200 }, (_, n) => ({ id: `f${n}`, lane: "code", round: 1, severity: "low", path: `src/file${n}.ts`, line: n, claim: "x".repeat(300), evidence: "", check: "confirmed", status: "open", blocks: true }));
    const big = runPageMarkdown(runPageModel(taskDetail({ findings: many }), NOW), null);
    expect(big.length).toBeLessThanOrEqual(RUN_COMMENT_CAP);
    expect(big).toMatch(/more/);
  });
});

describe("the model's stored proof", () => {
  const head = `e7d03bb${"1".repeat(33)}`;
  const check = { label: "pnpm lint", outcome: "pass", exit_code: 0, duration_ms: 3000, proves: "Style.", commit: "e7d03bb" };
  const withProof = (proof: unknown) =>
    runPageModel(taskDetail(), "2026-11-08T00:00:00Z", runPage({ pull: { number: 142, branch: "b", commit: "c", head: "a41c9e2", proof: proof as never } }));

  it("runpage-stale: carries a stored proof for the head, with its checks cleaned again and the broken ones first", () => {
    const model = withProof({
      head: head.toUpperCase(),
      outcome: "failed",
      at: "2026-11-07T15:10:00Z",
      checks: [check, { ...check, label: "pnpm test /Users/anh/secret", outcome: "fail", exit_code: 1 }],
    });
    expect(model.pull?.proof?.head).toBe(head);
    expect(model.pull?.proof?.passed).toBe(false);
    expect(model.pull?.proof?.checks.map((one) => one.outcome)).toEqual(["fail", "pass"]);
    expect(model.pull?.proof?.checks[0]?.command).toBe("pnpm test [path hidden]");
  });

  it("runpage-stale: ignores a proof whose head is not a hash or whose verdict is not passed or failed", () => {
    expect(withProof({ head: "not a hash", outcome: "passed", at: "", checks: [] }).pull?.proof).toBeNull();
    expect(withProof({ head, outcome: "maybe", at: "", checks: [] }).pull?.proof).toBeNull();
    expect(withProof(null).pull?.proof).toBeNull();
  });
});

describe("the plan in the saved page and the PR comment", () => {
  const withPlan = runPageModel(taskDetail(), NOW, runPage({
    plan: [
      { step: `Inspect auth/redirect.ts ${HOSTILE}`, engine: "claude", status: "completed" },
      { step: "Use token=hunter2value in /Users/anhdang/repo/a.ts", engine: "codex", status: "running" },
      { step: "Verify login redirect", engine: "claude", status: "pending" },
    ],
  }));

  it("includes ordered, sanitized plan steps and status in the saved HTML and honors include.plan", () => {
    const html = runPageHtml(withPlan);
    expect(html).toContain("<h2>Plan</h2>");
    expect(html).toContain("3 steps · 1 done");
    expect(html).toContain("Done");
    expect(html).toContain("Working");
    expect(html).toContain("Waiting");
    expect(html).not.toMatch(/<script/i);
    expect(html).not.toMatch(/hunter2value|anhdang/);
    const tags = [...html.matchAll(/<\/?([a-z0-9]+)([^>]*)>/gi)];
    const allowed = new Set(["html", "head", "meta", "title", "style", "body", "main", "h1", "h2", "p", "span", "dl", "dt", "dd", "ul", "ol", "li", "strong", "code", "br"]);
    for (const [, name, attrs] of tags) {
      expect(allowed.has(name!.toLowerCase())).toBe(true);
      expect(attrs).not.toMatch(/\son\w+=|javascript:|src=|href=|url\(/i);
    }

    const excluded = runPageHtml(withPlan, { ...INCLUDE_ALL, plan: false });
    expect(excluded).not.toContain("<h2>Plan</h2>");
    expect(excluded).not.toContain("Verify login redirect");
  });

  it("includes escaped numbered plan steps in the PR comment and honors include.plan", () => {
    const md = runPageMarkdown(withPlan, 142);
    expect(md).toContain("Plan: 3 steps · 1 done");
    expect(md).toContain("1. Inspect");
    expect(md).toContain("3. Verify login redirect (claude · Waiting)");
    expect(md).not.toMatch(/(^|[^\\])</);
    expect(md).not.toContain("](");
    expect(md).not.toMatch(/@octocat|#123|https?:\/\/|www\.|hunter2value|anhdang/);

    const excluded = runPageMarkdown(withPlan, 142, false, { ...INCLUDE_ALL, plan: false });
    expect(excluded).not.toContain("Plan:");
    expect(excluded).not.toContain("Verify login redirect");
  });

  it("omits the Plan section when the run reported no plan or has no run read, and sizes it as 0", () => {
    const emptyPlan = runPageModel(taskDetail(), NOW, runPage({ plan: [] }));
    expect(runPageHtml(emptyPlan)).not.toContain("<h2>Plan</h2>");
    expect(runPageMarkdown(emptyPlan, 142)).not.toContain("Plan:");
    expect(sizesOf(emptyPlan, DEFAULT_CHOICES).plan).toBe(0);

    const noRun = runPageModel(taskDetail(), NOW);
    expect(runPageHtml(noRun)).not.toContain("<h2>Plan</h2>");
    expect(runPageMarkdown(noRun, 142)).not.toContain("Plan:");
    expect(sizesOf(noRun, DEFAULT_CHOICES).plan).toBe(0);

    expect(sizesOf(withPlan, DEFAULT_CHOICES).plan).toBeGreaterThan(0);
  });
});

describe("the diff in the saved page and the PR comment", () => {
  const withDiff = runPageModel(taskDetail(), NOW, runPage(), taskArtifacts());

  it("includes sanitized diff summary, base commit, files and counts in the saved HTML and honors include.diff", () => {
    const html = runPageHtml(withDiff);
    expect(html).toContain("<h2>Diff</h2>");
    expect(html).toContain("2 files · +18 −4");
    expect(html).toContain("base <code>0b1e5f0</code>");
    expect(html).toContain("<code>auth/redirect.ts</code>");
    expect(html).toContain("modified");
    expect(html).toContain("+12 −3");
    expect(html).toContain("<code>auth/redirect.test.ts</code>");
    expect(html).toContain("+6 −1");

    const excluded = runPageHtml(withDiff, { ...INCLUDE_ALL, diff: false });
    expect(excluded).not.toContain("<h2>Diff</h2>");
    expect(excluded).not.toContain("2 files · +18 −4");
  });

  it("escapes hostile diff paths and base commit and hides machine paths or secrets in HTML", () => {
    const hostile = runPageModel(
      taskDetail(),
      NOW,
      runPage(),
      taskArtifacts({
        diff: {
          base: `0b1e5f0${HOSTILE}`,
          files: [
            { path: `src/${HOSTILE}.ts`, status: "added", added: 5, removed: 0 },
            { path: "/Users/anhdang/secret/token=sk-abcdefghijklmnopqrstuvwx", status: "deleted", added: 0, removed: 3 },
          ],
          files_total: 2,
          added: 5,
          removed: 3,
          truncated: false,
        },
      }),
    );
    const html = runPageHtml(hostile);
    expect(html).toContain("<h2>Diff</h2>");
    expect(html).not.toMatch(/<script/i);
    expect(html).not.toMatch(/<img/i);
    expect(html).not.toMatch(/anhdang|sk-abcdefghijklmnopqrstuvwx/);
    expect(html).toContain("&lt;script&gt;");
    const tags = [...html.matchAll(/<\/?([a-z0-9]+)([^>]*)>/gi)];
    const allowed = new Set(["html", "head", "meta", "title", "style", "body", "main", "h1", "h2", "p", "span", "dl", "dt", "dd", "ul", "ol", "li", "strong", "code", "br"]);
    for (const [, name, attrs] of tags) {
      expect(allowed.has(name!.toLowerCase())).toBe(true);
      expect(attrs).not.toMatch(/\son\w+=|javascript:|src=|href=|url\(/i);
    }
  });

  it("includes escaped diff lines in the PR comment, honors include.diff, and works even when run read is absent", () => {
    const md = runPageMarkdown(withDiff, 142);
    expect(md).toContain("Diff: 2 files · \\+18 −4 (base 0b1e5f0)");
    expect(md).toContain("- auth/redirect.ts (modified, \\+12 −3)");
    expect(md).toContain("- auth/redirect.test.ts (modified, \\+6 −1)");

    const excluded = runPageMarkdown(withDiff, 142, false, { ...INCLUDE_ALL, diff: false });
    expect(excluded).not.toContain("Diff:");
    expect(excluded).not.toContain("\\+18 −4");

    const noRunWithDiff = runPageModel(taskDetail(), NOW, undefined, taskArtifacts());
    expect(runPageHtml(noRunWithDiff)).toContain("<h2>Diff</h2>");
    expect(runPageMarkdown(noRunWithDiff, 142)).toContain("Diff: 2 files · \\+18 −4");
  });

  it("neutralises hostile Markdown inside diff paths and keeps the comment within RUN_COMMENT_CAP", () => {
    const manyFiles = Array.from({ length: 60 }, (_unused, at) => ({
      path: `src/dir-${at}/${HOSTILE}.ts`,
      status: "modified",
      added: 2,
      removed: 1,
    }));
    const model = runPageModel(
      taskDetail(),
      NOW,
      runPage({ prompt: { text: "x".repeat(2000), hidden: false, truncated: false } }),
      taskArtifacts({
        diff: {
          base: "0b1e5f00c0ffee0123456789abcdef0123456789b",
          files: manyFiles,
          files_total: 65,
          added: 130,
          removed: 65,
          truncated: true,
        },
      }),
    );
    expect(model.diff?.files).toHaveLength(50);
    expect(model.diff?.truncated).toBe(true);
    const html = runPageHtml(model);
    expect(html).toContain("15 more files are not listed.");

    const md = runPageMarkdown(model, 142, true);
    expect(md.length).toBeLessThanOrEqual(RUN_COMMENT_CAP);
    expect(md.endsWith(SAVED_ON_DEVICE)).toBe(true);
    expect(md).not.toMatch(/(^|[^\\])</);
    expect(md).not.toContain("](");
    expect(md).not.toMatch(/@octocat|#123|https?:\/\/|www\./);
  });

  it("omits the Diff section when the diff is empty or unavailable and sizes it as 0", () => {
    const emptyDiff = runPageModel(
      taskDetail(),
      NOW,
      runPage(),
      taskArtifacts({
        diff: { base: "0b1e5f0", files: [], files_total: 0, added: 0, removed: 0, truncated: false },
      }),
    );
    expect(runPageHtml(emptyDiff)).not.toContain("<h2>Diff</h2>");
    expect(runPageMarkdown(emptyDiff, 142)).not.toContain("Diff:");
    expect(sizesOf(emptyDiff, DEFAULT_CHOICES).diff).toBe(0);

    const absentDiff = runPageModel(taskDetail(), NOW, runPage(), emptyTaskArtifacts());
    expect(absentDiff.diff).toBeNull();
    expect(absentDiff.diffAbsent).toBe("no_checkout");
    expect(runPageHtml(absentDiff)).not.toContain("<h2>Diff</h2>");
    expect(runPageMarkdown(absentDiff, 142)).not.toContain("Diff:");
    expect(sizesOf(absentDiff, DEFAULT_CHOICES).diff).toBe(0);

    const noArtifacts = runPageModel(taskDetail(), NOW, runPage());
    expect(noArtifacts.diff).toBeNull();
    expect(sizesOf(noArtifacts, DEFAULT_CHOICES).diff).toBe(0);

    expect(sizesOf(withDiff, DEFAULT_CHOICES).diff).toBeGreaterThan(0);
  });

  it("withholds added_checks until finished and cleans hostile text when finished", () => {
    const running = runPageModel(
      taskDetail(),
      NOW,
      runningRunPage({
        added_checks: [
          {
            id: "chk-1",
            kind: "command",
            proves: "Should stay withheld while running",
            does_not_prove: null,
            label: "npm test",
            created_at: NOW,
          },
        ],
      }),
    );
    expect(running.addedChecks).toEqual([]);

    const finished = runPageModel(
      taskDetail(),
      NOW,
      runPage({
        added_checks: [
          {
            id: "chk-1",
            kind: "test",
            proves: `Covers ${HOSTILE}`,
            does_not_prove: null,
            label: "pnpm test redirect",
            created_at: NOW,
          },
        ],
      }),
    );
    expect(finished.addedChecks).toHaveLength(1);
    expect(finished.addedChecks[0]!.label).toBe("pnpm test redirect");
    const html = runPageHtml(finished);
    expect(html).toContain("Saved · not run");
    expect(html).not.toMatch(/<script|<img/i);
    const md = runPageMarkdown(finished, 142);
    expect(md).toContain("Saved · not run");
  });
});
