// Engineer Designs frames of the Run page, one test per screen the stage draws, titled by its frame id. Strings are the app's own;
// where the stage words a line differently, the app's line is asserted. Written against the page as it is on main (the page
// draws once both of its reads answered, frame `runpage-loading`), so each test waits for a record from the run read.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { FlowRunCheck } from "../../../generated/FlowRunCheck";
import { useUi } from "../../../product/state/ui";
import { setViewportWidth } from "../../../test-support";
import { runPage, taskDetail } from "./fixture";
import { RunPage } from "./RunPage";
import { runPageHtml, runPageModel } from "./runExport";

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

beforeEach(() => {
  vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ code: "not_found", message: "task not found" }, 404))));
  useUi.setState({ toasts: [] });
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

/** The three checks the stage draws, in the order it draws them. */
const THREE: FlowRunCheck[] = [
  { label: "pnpm lint", outcome: "pass", exit_code: 0, duration_ms: 4000, proves: "The changed files follow the style rules.", commit: "a41c9e2" },
  { label: "pnpm test auth", outcome: "pass", exit_code: 0, duration_ms: 22000, proves: "next=//evil.com is rejected and next=/billing is kept.", commit: "a41c9e2" },
  { label: "pnpm test:e2e --project=macos", outcome: "pass", exit_code: 0, duration_ms: 108000, proves: "Login returns to the page people came from.", commit: "a41c9e2" },
];

const readRun = (body: ReturnType<typeof runPage>) => vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(body))));
/** The commands of the checks, in the order the page draws them (a finding's `code` is its place, so only `pnpm` ones count). */
const drawnCommands = (container: HTMLElement) => [...container.querySelectorAll(".rp-sec li code")].map((one) => one.textContent ?? "").filter((text) => text.startsWith("pnpm"));

it("runpage: a crew's Run page draws the header, the actions, the brief, the checks, the findings, what was not verified and the run proof", async () => {
  readRun(runPage({ checks: THREE }));
  const { container } = render(<RunPage detail={taskDetail()} pull={142} />);
  await screen.findByText("pnpm lint");
  expect(screen.getByRole("heading", { name: "Use next in the auth redirect" })).toBeVisible();
  expect(screen.getByText("Passed", { selector: ".rp-chip" })).toBeVisible();
  expect(screen.getByText("Crew crew-redirect · round 2 · 2026-11-07 14:58 UTC")).toBeVisible();
  expect(screen.getByText("On this device. Nothing is uploaded.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Save as file" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Copy PR comment" })).toBeEnabled();
  // The sections, in the order the page draws them, with the signed proof last.
  expect([...container.querySelectorAll(".rp-sec h3")].map((heading) => heading.textContent)).toEqual([
    "Brief", "Checks", "Not verified", "Commit and pull request", "Findings", "Gates", "Merge", "Run proof · Use next in the auth redirect",
  ]);
  expect(screen.getByRole("heading", { name: "Prompt" })).toBeVisible();
  expect(screen.getByText("Return people to the page they came from. Add tests.")).toBeVisible();
  expect(screen.getByText("Your words.")).toBeVisible();
  expect(screen.getByText("The mobile app’s redirect: no check covers it.")).toBeVisible();
  expect(screen.getByText("#142")).toBeVisible();
  expect(screen.getByText("crew/task-redirect")).toBeVisible();
  // The Run proof section offers Verify and carries no example value.
  expect(screen.getByText("This page is a snapshot of this device’s records.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Verify" })).toBeEnabled();
  expect(container.textContent).not.toMatch(/7F3A|crew-result/);
});

it("runpage-findings: each check shows its command, exit code, duration, commit and what it proves, and each finding its place, who found it and how it ended", async () => {
  readRun(runPage({ checks: THREE }));
  const { container } = render(<RunPage detail={taskDetail()} pull={142} />);
  await screen.findByText("pnpm lint");
  expect(screen.getByRole("heading", { name: "Checks" })).toBeVisible();
  expect(screen.getByText("3 of 3 passed")).toBeVisible();
  expect(drawnCommands(container)).toEqual(["pnpm lint", "pnpm test auth", "pnpm test:e2e --project=macos"]);
  expect(screen.getAllByText("exit 0")).toHaveLength(3);
  for (const duration of ["4 s", "22 s", "1 min 48 s"]) expect(screen.getByText(duration)).toBeVisible();
  expect(screen.getAllByText("commit a41c9e2")).toHaveLength(3);
  for (const proves of THREE.map((check) => check.proves)) expect(screen.getByText(proves)).toBeVisible();
  expect(screen.getAllByText("pass")).toHaveLength(3);
  const findings = within(screen.getByRole("heading", { name: "Findings" }).closest(".rp-sec") as HTMLElement);
  expect(findings.getByText("next accepts //host as a path")).toBeVisible();
  expect(findings.getByText("auth/redirect.ts:18")).toBeVisible();
  expect(findings.getByText("security · round 1 · high · Confirmed · Fixed")).toBeVisible();
  expect(findings.getByText("The full next value is logged")).toBeVisible();
  expect(findings.getByText("auth/redirect.ts:31")).toBeVisible();
  expect(findings.getByText("code · round 1 · low · Unconfirmed · Superseded")).toBeVisible();
  // Only confirmed findings block, and the page says the model reviews are advisory.
  expect(findings.getByText("Only confirmed findings block. Model reviews are advisory.")).toBeVisible();
  expect(findings.queryByText("blocks")).toBeNull();
});

it("runpage-failed: a run that did not pass says so first, in the header and in a banner, with the failing check at the top of Checks and what was not verified listed", async () => {
  const e2e: FlowRunCheck = { label: "pnpm test:e2e --project=macos", outcome: "fail", exit_code: 1, duration_ms: 108000, proves: "Login returns to the page people came from.", commit: "a41c9e2" };
  readRun(runPage({
    state: "failed",
    checks: [THREE[0]!, THREE[1]!, e2e],
    not_verified: ["Login returning to the page people came from: the e2e check failed.", "The mobile app’s redirect: no check covers it."],
  }));
  const failed = taskDetail({ row: { ...taskDetail().row, state: "failed", cells: [{ stage: "checks", state: "failed", passed: 2, of: 3 }] } });
  const { container } = render(<RunPage detail={failed} pull={142} />);
  await screen.findByText("pnpm lint");
  // Failed in the header and in the banner, before any section, and never read as a pass.
  expect(screen.getByText("Failed", { selector: ".rp-chip" })).toHaveClass("rp-fail");
  expect(screen.queryByText("Passed", { selector: ".rp-chip" })).toBeNull();
  expect(screen.getByRole("alert")).toHaveTextContent("Failed: this run did not pass. Check the checks and the findings before relying on it.");
  expect(container.querySelector(".rp-banner")!.compareDocumentPosition(container.querySelector(".rp-sec")!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  // The failing check leads the list, with its own exit code and duration; the two that passed follow in the read's order.
  expect(screen.getByText("2 of 3 passed")).toHaveClass("rp-fail");
  expect(drawnCommands(container)).toEqual(["pnpm test:e2e --project=macos", "pnpm lint", "pnpm test auth"]);
  expect(screen.getByText("fail")).toBeVisible();
  expect(screen.getByText("exit 1")).toBeVisible();
  expect(screen.getByText("1 min 48 s")).toBeVisible();
  // What was not verified is listed, and saving or copying a failed run is still the person's choice.
  const notVerified = within(screen.getByRole("heading", { name: "Not verified" }).closest(".rp-sec") as HTMLElement);
  expect(notVerified.getAllByRole("listitem").map((item) => item.textContent)).toEqual([
    "Login returning to the page people came from: the e2e check failed.",
    "The mobile app’s redirect: no check covers it.",
  ]);
  expect(screen.getByRole("button", { name: "Save as file" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Copy PR comment" })).toBeEnabled();
});

it("runpage-copied: after Copy PR comment the page says when it was copied and that the person pastes it into the pull request, and posts nothing", async () => {
  const write = vi.fn((_text: string) => Promise.resolve());
  const user = userEvent.setup();
  Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
  readRun(runPage({ checks: THREE }));
  render(<RunPage detail={taskDetail()} pull={142} />);
  await screen.findByText("pnpm lint");
  expect(screen.queryByRole("status")).toBeNull();
  // The page's Copy PR comment opens the save-or-copy panel first (frame `runpage-publish-menu`); the copy is the panel's.
  await user.click(screen.getByRole("button", { name: "Copy PR comment" }));
  expect(write).not.toHaveBeenCalled();
  await user.click(within(screen.getByRole("dialog", { name: "Save or copy this run" })).getByRole("button", { name: "Copy PR comment" }));
  expect(write).toHaveBeenCalledTimes(1);
  expect(write.mock.calls[0]![0]).toContain("#142");
  const status = await screen.findByRole("status");
  expect(status.textContent).toMatch(/^Copied to the clipboard on \d{4}-\d{2}-\d{2} \d{2}:\d{2} UTC\. Paste it into a comment on pull request #142 yourself\.$/);
  // Copying is local: every request the page made is a read, and the page itself did not change.
  for (const [, init] of vi.mocked(fetch).mock.calls) expect(init?.method ?? "GET").toBe("GET");
  expect(screen.getByRole("button", { name: "Copy PR comment" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Save as file" })).toBeEnabled();
});

it("runpage-static: the saved page is one static page that says it is a snapshot made on this device, with the result, the brief, the checks, the findings and what was not verified", async () => {
  const html = runPageHtml(runPageModel(taskDetail(), "2026-11-07T15:02:00Z", runPage({ checks: THREE })));
  const page = new DOMParser().parseFromString(html, "text/html");
  // No script, no link, no remote resource: a reader needs no account and no app around it.
  expect(page.querySelectorAll("script, a, img, link, iframe")).toHaveLength(0);
  expect(page.querySelector('meta[http-equiv="Content-Security-Policy"]')!.getAttribute("content")).toContain("default-src 'none'");
  expect(page.title).toBe("Use next in the auth redirect · run page");
  expect(page.querySelector("h1")!.textContent).toBe("Use next in the auth redirect");
  expect(page.querySelector(".chip")!.textContent).toBe("Passed");
  const text = page.body.textContent ?? "";
  expect(text).toContain("Crew crew-redirect · round 2 · 2026-11-07 14:58 UTC");
  expect(text).toContain("This page is a snapshot made on the device that ran the crew, on 2026-11-07 15:02 UTC. It does not update, and nothing was uploaded.");
  expect([...page.querySelectorAll("h2")].map((heading) => heading.textContent)).toEqual([
    "Brief", "Prompt", "Checks", "Findings", "Gates", "Merge", "Commit and pull request", "Not verified",
  ]);
  for (const line of ["3 of 3 passed", "pnpm lint", "pnpm test:e2e --project=macos", "exit 0", "1 min 48 s", "Proves: Login returns to the page people came from.", "commit a41c9e2",
    "next accepts //host as a path", "auth/redirect.ts:18", "Confirmed", "Fixed", "The mobile app’s redirect: no check covers it."]) expect(text).toContain(line);
  // The missing pull request URL and head are named neutrally without Planned or fabricated values.
  expect(text).toContain("Not recorded on this page: Pull request URL and head (stale proof). Only confirmed findings block; model reviews are advisory.");
  expect(text).not.toContain("Planned");
  expect(text).not.toMatch(/7F3A|crew-result|orbyn verify/);
});

it("runpage-narrow: renders the single-column Run page with Save as file and Copy PR comment, Checks, Signed proof and Findings at 640 px, and declares column stacking in CSS", async () => {
  const priorWidth = window.innerWidth;
  setViewportWidth(640);
  try {
    readRun(runPage({ checks: THREE }));
    const { container } = render(<RunPage detail={taskDetail()} pull={142} />);
    await screen.findByText("pnpm lint");
    expect(screen.getByRole("heading", { name: "Use next in the auth redirect" })).toBeVisible();
    expect(screen.getByText("Passed", { selector: ".rp-chip" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Save as file" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Copy PR comment" })).toBeEnabled();
    expect(screen.getByText("Workers run as you, with your machine’s permissions.")).toBeVisible();
    expect(screen.getByText("Return people to the page they came from. Add tests.")).toBeVisible();
    expect(screen.getByText("3 of 3 passed")).toBeVisible();
    expect(screen.getByText("This page is a snapshot of this device’s records.")).toBeVisible();
    expect(screen.getByText("next accepts //host as a path")).toBeVisible();
    expect(screen.getByText("Only confirmed findings block. Model reviews are advisory.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "More sections" })).toBeNull();
    expect(container.querySelector(".rp")).not.toBeNull();

    const css = readFileSync(join(process.cwd(), "src/features/crew/runpage/runpage.css"), "utf8");
    expect(css).toMatch(/\.rp\s*\{[^}]*flex-direction:\s*column;[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*anywhere;/s);
    expect(css).toMatch(/\.rp-actions\s*\{[^}]*flex-wrap:\s*wrap;/s);
    const narrowBlock = [...css.matchAll(/@media\s*\(max-width:\s*480px\)\s*\{(?:[^{}]|\{[^}]*\})*\}/g)].map((match) => match[0]).join("\n");
    expect(narrowBlock).toMatch(/\.rp-sec dl\s*\{\s*grid-template-columns:\s*1fr;\s*\}/s);
  } finally {
    Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: priorWidth });
  }
});

it("pagecheck-narrow-window: stacks Preview, Accessibility, Performance, and Visual check cards in one column below 640 px with contained tables and evidence", async () => {
  const priorWidth = window.innerWidth;
  const user = userEvent.setup();
  setViewportWidth(639);
  try {
    readRun(runPage({
      state: "failed",
      checks: [
        { label: "preview: not run by this version. Needs a browser engine.", outcome: "skipped", duration_ms: 0, proves: "The login page loads with no console errors.", commit: "a41c9e2", kind: "preview", limit: "Needs a browser engine." },
        { label: "preview: The browser could not load the page.", outcome: "error", duration_ms: 1200, proves: "The login page responds cleanly.", commit: "a41c9e2", kind: "preview" },
        { label: "accessibility_audit: login page", outcome: "fail", duration_ms: 2100, proves: "No serious accessibility violations.", commit: "a41c9e2", kind: "accessibility_audit", page: { kind: "accessibility", violations: 3, minor: 0, moderate: 1, serious: 1, critical: 1, rules: ["color-contrast", "image-alt"], truncated: false } },
        { label: "performance_budget: login page", outcome: "fail", duration_ms: 3400, proves: "LCP stays within budget.", commit: "a41c9e2", kind: "performance_budget", page: { kind: "performance", metric: "largest-contentful-paint", measured: 3180, limit: 2500, unit: "ms", truncated: false } },
        { label: "visual_compare: login page", outcome: "fail", duration_ms: 1800, proves: "Login screenshot stays within pixel budget.", commit: "a41c9e2", kind: "visual_compare", page: { kind: "visual", differing_pixels: 4200, total_pixels: 1024000, limit_ppm: 1000, truncated: false } },
      ],
      not_verified: ["preview: not run by this version. Needs a browser engine.", "preview: The browser could not load the page."],
    }));
    const { container } = render(<RunPage detail={taskDetail({ row: { ...taskDetail().row, state: "failed" } })} pull={142} />);
    await screen.findByText("accessibility_audit: login page");

    const checksList = container.querySelector(".rp-checks") as HTMLElement;
    expect(checksList).not.toBeNull();
    const cards = [...checksList.querySelectorAll(".rp-check")];
    expect(cards).toHaveLength(5);
    expect(screen.getAllByLabelText("What the page check saw")).toHaveLength(3);
    expect(screen.getByText("Critical 1 · Serious 1 · Moderate 1")).toBeVisible();
    expect(screen.getByText("largest-contentful-paint: 3,180 ms against a limit of 2,500 ms.")).toBeVisible();
    expect(screen.getByText("4,200 of 1,024,000 pixels differ.")).toBeVisible();
    expect(screen.getByText("preview: not run by this version. Needs a browser engine.", { selector: ".rp-check code" })).toBeVisible();

    // Opening the publish preview mounts `.rp-table` inside `.rp-table-wrap` without widening the viewport.
    await user.click(screen.getByRole("button", { name: "Save as file" }));
    await user.click(within(screen.getByRole("dialog", { name: "Save or copy this run" })).getByRole("button", { name: "Preview what is saved or copied" }));
    const previewDialog = screen.getByRole("dialog", { name: "Preview: what is saved or copied" });
    expect(previewDialog.querySelector(".rp-table-wrap > table.rp-table")).not.toBeNull();
    expect(document.documentElement.scrollWidth).toBeLessThanOrEqual(document.documentElement.clientWidth);

    const css = readFileSync(join(process.cwd(), "src/features/crew/runpage/runpage.css"), "utf8");
    expect(css).toMatch(/\.rp\s*\{[^}]*container-type:\s*inline-size;/s);
    expect(css).toMatch(/\.rp-sec\s*\{[^}]*min-width:\s*0;/s);
    expect(css).toMatch(/\.rp-evidence\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-x:\s*auto;[^}]*overflow-wrap:\s*anywhere;/s);
    expect(css).toMatch(/\.rp-table-wrap\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-x:\s*auto;/s);
    for (const query of [/@media\s*\(max-width:\s*639px\)/g, /@container\s*\(max-width:\s*639px\)/g]) {
      const blocks = [...css.matchAll(new RegExp(`${query.source}\\s*\\{(?:[^{}]|\\{[^}]*\\})*\\}`, "g"))].map((m) => m[0]).join("\n");
      expect(blocks).toMatch(/\.rp\s+\.rp-checks\s*\{[^}]*display:\s*grid;[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\);[^}]*min-width:\s*0;/s);
      expect(blocks).toMatch(/\.rp\s+\.rp-check,\s*\.rp\s+\.rp-checks\s*>\s*li\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-wrap:\s*anywhere;/s);
    }
  } finally {
    Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: priorWidth });
  }
});
