// @vitest-environment node
import { readFileSync, readdirSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { beforeAll, describe, expect, it } from "vitest";
// @ts-expect-error plain modules shared with the render script
import { FRAMES } from "./catalog.mjs";
// @ts-expect-error plain modules shared with the render script
import { MARKER, askForFrames, buildComment } from "./comment.mjs";
// @ts-expect-error plain modules shared with the render script
import { MAX_FRAMES, framesBuilt, selectFrames } from "./frames.mjs";

type Built = { line: "missing" | "empty" | "none" | "ids"; ids: string[]; version: string | null };
const built = framesBuilt as (body: string | null) => Built;
const pick = selectFrames as (ids: string[], known: Record<string, unknown>, max?: number) => { use: string[]; unknown: string[]; over: string[] };
const comment = buildComment as (p: Record<string, unknown>) => string;
const ask = askForFrames as (reason: string) => string;
const catalog = FRAMES as Record<string, { route: string; scenario?: string; width?: number; pre?: unknown[]; steps?: { do: string }[] }>;

const web = process.cwd();
const repo = join(web, "..");
const workflow = (name: string) => readFileSync(join(repo, ".github/workflows", name), "utf8");

describe("the Frames built line", () => {
  it("reads the frame ids and the design version", () => {
    expect(built("## Summary\n\n- x\n\nFrames built: pr-list-failed, pr-detail-running @ v56\n\n## Testing")).toEqual({
      line: "ids",
      ids: ["pr-list-failed", "pr-detail-running"],
      version: "v56",
    });
  });

  it("keeps an id that has an @ of its own, and a list without a version", () => {
    expect(built("Frames built: a@1 b")).toEqual({ line: "ids", ids: ["a@1", "b"], version: null });
    expect(built("- Frames built: `shell-home`, `shell-home`  @  v50")).toEqual({ line: "ids", ids: ["shell-home"], version: "v50" });
  });

  it("accepts an exact Git artifact revision without inventing a numbered version", () => {
    const revision = "a582a9ba4fb950d4024ac50541a63e9c01f7669a";
    expect(built(`Frames built: flow-offline, lane-same-engine @ git:${revision}`)).toEqual({
      line: "ids", ids: ["flow-offline", "lane-same-engine"], version: `git:${revision}`,
    });
    expect(built("Frames built: flow-offline @ git:short").version).toBeNull();
  });

  it("says none when the pull request draws nothing", () => {
    expect(built("Frames built: none")).toMatchObject({ line: "none", ids: [] });
    expect(built("Frames built: n/a @ v56")).toMatchObject({ line: "none" });
  });

  it("asks when the line is missing or empty, and the template's own example in a comment does not count", () => {
    expect(built("## Summary\n- x").line).toBe("missing");
    expect(built(null).line).toBe("missing");
    expect(built("Frames built:").line).toBe("empty");
    expect(built("<!-- Frames built: shell-home @ v56 -->\n\nFrames built:\n").line).toBe("empty");
  });
});

describe("which frames are drawn", () => {
  const known = Object.fromEntries(Array.from({ length: 20 }, (_, i) => [`f${i}`, {}]));

  it("draws the frames the catalog knows, names the ones it does not, and stops at 12", () => {
    const ids = [...Array.from({ length: 14 }, (_, i) => `f${i}`), "nope"];
    const r = pick(ids, known);
    expect(MAX_FRAMES).toBe(12);
    expect(r.use).toHaveLength(12);
    expect(r.over).toEqual(["f12", "f13"]);
    expect(r.unknown).toEqual(["nope"]);
  });
});

describe("the catalog", () => {
  it("only names routes the app has, and steps the shooter can run", () => {
    const verbs = ["click", "hover", "focus", "fill", "select", "press", "route", "offline", "wait", "scroll", "contextmenu", "file", "drag", "drop", "resizePanel", "readHistory", "moveFocus"];
    for (const [id, frame] of Object.entries(catalog)) {
      expect(frame.route, id).toMatch(/^#\/(pulls|threads|settings|new)?/);
      for (const step of frame.steps ?? []) expect(verbs, id).toContain(step.do);
    }
    expect(Object.keys(catalog).length).toBeGreaterThan(20);
  });

  it("opens the step watch through real controls and stops at the handoff preview", () => {
    const watches = Object.entries(catalog).filter(([id]) => id.startsWith("crew-step-watch-"));
    expect(watches).toHaveLength(23);
    for (const [id, frame] of watches) expect(frame.scenario).toEqual(id);
    expect(catalog["crew-step-watch-setup"]?.steps).toMatchObject([
      { do: "click", name: "#184, Pull requests" }, { do: "click", name: "Watch this step" },
      { do: "select", label: "Plan step", value: "verify" },
    ]);
    for (const state of ["handoff", "blocked", "assigned"]) {
      expect(catalog[`crew-step-watch-${state}`]).toMatchObject({ route: "#/crew/inbox", steps: [
        { do: "click", role: "button", name: "Review fix with Crew", exact: true },
      ] });
    }
    expect(catalog["crew-step-watch-narrow"]).toMatchObject({ route: "#/crew/inbox", width: 320 });
    expect(catalog["crew-step-watch-revoked"]).toMatchObject({ route: "#/crew/activity?project=p-app", steps: [] });
    expect(catalog["crew-step-watch-activity"]?.route).toEqual("#/crew/activity?project=p-app");
  });

  it("opens invoice previews using the app’s real controls", () => {
    for (const [id, name] of [
      ["attach", "Attach plan"], ["revise", "Revise plan"],
      ["detach", "Detach plan"], ["compare", "Compare revisions"], ["continue", "Continue in new session…"],
    ]) {
      const frame = catalog[`eng2-plan-${id}`]!;
      expect(frame.steps?.[0]).toMatchObject({ do: "click", role: "button", name: "Session" });
      expect(frame.steps?.[1]).toMatchObject({ do: "click", role: "button", name });
      expect(frame.scenario).toBe(id === "attach" ? "invoice-session" : "invoice-plan");
    }
    // The preview stops before the confirmation that would create a thread.
    expect(catalog["eng2-plan-continue"]?.steps).toHaveLength(2);
    expect(catalog["eng2-plan-dependencies"]).toMatchObject({
      scenario: "invoice-plan", route: "#/threads/t-done",
      steps: [{ name: "Session" }, { name: "Revise plan" }, { name: "Prerequisites for step 3" },
        { role: "checkbox", name: "Resolve two failed date edits" }, { do: "hover", text: "Waiting for Resolve two failed date edits" }],
    });
    expect(catalog["eng2-plan-draft"]).toMatchObject({
      scenario: "invoice-plan", route: "#/threads/t-done",
      steps: [{ name: "Session" }, { name: "Revise plan" }, { do: "file", sessionDraft: {
        threadId: "t-done", projectId: "p-app", revision: 1, plan: { id: "plan-t-done-1" },
      } }],
    });
    expect(catalog["eng2-session"]?.scenario).toBe("invoice-session");
    expect(catalog["eng2-session-narrow"]).toMatchObject({
      width: 375, scenario: "invoice-plan",
      steps: [{ role: "button", name: "Thread menu" }, { role: "menuitem", name: "Session" }],
    });
    expect(catalog["eng2-save-memory"]).toMatchObject({
      scenario: "invoice-plan", route: "#/threads/t-done",
      steps: [{ do: "moveFocus", selector: '.msg-user [aria-label="Save as memory"]', key: "Enter" }],
    });
    expect(catalog["eng2-turn-skills"]).toMatchObject({
      scenario: "invoice-skills", route: "#/threads/t-done",
      steps: [{ do: "moveFocus", text: "Skills loaded · 1", key: "Enter", target: ".turn-skills[open] > summary" }],
    });
    expect(catalog["eng2-activity-outcome"]?.scenario).toBe("invoice-outcome");
    expect(catalog["eng2-activity-outcome"]?.steps?.at(-1)).toMatchObject({ role: "button", name: "Read · invoices.csv × 3" });
    expect(catalog["eng2-activity-failure"]?.steps?.slice(0, -1)).toEqual(catalog["eng2-activity"]?.steps);
    expect(catalog["eng2-activity-failure"]?.steps?.at(-1)).toMatchObject({ role: "radio", name: "Failures" });
    expect(catalog["eng2-step-search"]).toMatchObject({
      route: "#/threads/t-tools", scenario: "invoice-jump",
      steps: [{ role: "button", name: "Quick jump" }, { role: "button", name: "Search plan steps" },
        { do: "fill", label: "Search plan steps", value: "failed date" }, { do: "hover", name: "Resolve two failed date edits" }],
    });
    expect(catalog["eng2-quick-jump"]).toMatchObject({
      route: "#/threads/t-tools", scenario: "invoice-jump",
      steps: [{ role: "button", name: "Quick jump" }, { do: "fill", label: "Search", value: "invoice" }],
    });
    expect(catalog["eng2-project-overview"]?.steps?.at(-1)).toMatchObject({ role: "menuitem", name: "Project overview" });
    expect(catalog["eng2-crew-activity"]).toMatchObject({ route: "#/crew/activity?project=p-app", scenario: "crew-invoice" });
    expect(catalog["eng2-plan-receipt"]).toMatchObject({ route: "#/threads/t-done", scenario: "invoice-receipt" });
    expect(catalog["eng2-plan-receipt"]?.steps).toContainEqual({ do: "fill", label: "Search activity", value: "Plan revision" });
    expect(catalog["eng2-run-decisions"]).toMatchObject({
      route: "#/crew/activity?project=p-app", scenario: "crew-decisions",
      steps: [
        { do: "click", role: "button", name: "Diagram this run", exact: true },
        { do: "click", role: "button", name: "Review · Fail · Finding · 2026-11-07 13:29:00 UTC", exact: true },
      ],
    });
    expect(catalog["eng2-run-diagram"]?.steps?.[0]).toMatchObject({ role: "button", name: "Diagram this run" });
  });

  it("resizes the same edited thread inside a desktop window for each panel width", () => {
    for (const width of [320, 380, 520, 720]) {
      const frame = catalog[`panel-workflow-${width}`];
      expect(frame?.route).toBe("#/threads/t-approval");
      expect(frame?.width).toBe(1600);
      expect(frame?.steps).toContainEqual(expect.objectContaining({ do: "fill", label: "Edit crates/orbyn-core/src/approvals.rs" }));
      expect(frame?.steps?.at(-1)).toEqual({ do: "resizePanel", width });
    }
    for (const [id, name] of [["more", "Open a tab"], ["add", "Open a tab"]]) {
      const steps = catalog[`panel-workflow-${id}`]?.steps ?? [];
      expect(steps.slice(0, -1)).toEqual(catalog["panel-workflow-380"]?.steps);
      expect(steps.at(-1)).toMatchObject({ do: "click", role: "button", name });
    }
    expect(catalog["panel-workflow-changes-wide"]?.steps?.at(-1)).toEqual({ do: "resizePanel", width: 720 });
  });

  it.each([["narrow", 440, 180, 320], ["wide", 900, 320, 736]] as const)(
    "captures the %s layout with a waiting terminal, pin, queue and scrollback",
    (size, panelWidth, sidebarWidth, width) => {
      const terminal = catalog[`layout-terminal-${size}`];
      expect(terminal?.steps).toContainEqual({ do: "resizePanel", width: panelWidth });
      expect(terminal?.steps?.at(-1)).toMatchObject({ do: "moveFocus", key: "ArrowRight", target: expect.stringContaining("Export tests") });
      const terminals = terminal?.pre?.[0] as { json: { id: string; title: string }[] };
      const waiting = terminals.json[1]!;
      expect(terminal?.pre?.[1]).toMatchObject({
        json: { items: [{ op: "waiting", terminal_id: waiting.id, terminal_title: waiting.title }] },
      });
      const sidebar = catalog[`layout-sidebar-${size}`];
      expect(sidebar).toMatchObject({ sidebarWidth });
      expect(sidebar?.pre?.[0]).toMatchObject({ threadMarks: { pinned_at: expect.any(String), woke_at: expect.any(String) } });
      expect(sidebar?.steps?.at(-1)).toMatchObject({ do: "moveFocus", key: "Tab", target: expect.stringContaining(".row-pin") });
      const queue = catalog[`layout-queue-${size}`];
      expect(queue).toMatchObject({ width, route: "#/threads/t-tools-live" });
      expect((queue?.pre?.[0] as { json: unknown[] }).json).toHaveLength(3);
      expect(queue?.steps?.at(-1)).toMatchObject({ do: "fill", label: "Find in thread" });
      expect(catalog[`layout-reading-${size}`]).toMatchObject({
        width, steps: [{ do: "readHistory" }, { do: "moveFocus", key: "Tab", target: expect.stringContaining("Cite in your message") }],
      });
    },
  );

  it.each([["narrow", 320], ["wide", 1440]] as const)(
    "keeps the Team setup prompt above an unsent draft in the %s window",
    (size, width) => {
      expect(catalog[`layout-team-${size}`]).toMatchObject({
        route: "#/threads/t-done", scenario: "crew", width,
        steps: [
          { do: "fill", label: "Message Explain how the event log resumes", value: "Keep the invoice date range inclusive." },
          { do: "readHistory" },
        ],
      });
    },
  );

  it.each([["narrow", 320], ["wide", 1440]] as const)(
    "shows the same Crew goal in both %s views",
    (size, width) => {
      const target = { route: "#/crew/activity?project=p-app&goal=t-done", scenario: "crew-goals", width };
      expect(catalog[`crew-goal-stages-${size}`]).toMatchObject({ ...target, steps: [] });
      expect(catalog[`crew-goal-timeline-${size}`]).toMatchObject({
        ...target, steps: [{ do: "click", role: "radio", name: "Timeline" }],
      });
    },
  );

  it("only uses mock scenarios that exist", () => {
    const api = ["api/types.ts", "api/reset.ts", "flow.ts"]
      .map((file) => readFileSync(join(web, "mock", file), "utf8")).join("\n");
    for (const [id, frame] of Object.entries(catalog)) {
      if (frame.scenario) expect(api, id).toContain(`"${frame.scenario}"`);
    }
  });

  it("is documented: every id is listed in docs/match-kit.md", () => {
    const doc = readFileSync(join(repo, "docs/match-kit.md"), "utf8");
    for (const id of Object.keys(catalog)) expect(doc, id).toContain(`\`${id}\``);
  });

  it("draws the narrow usage Limits tab at 640 px, as the frame asks", () => {
    expect(catalog["usage-claude-windows-narrow"]?.width).toBe(640);
    for (const [id, frame] of Object.entries(catalog)) {
      if (frame.width === undefined) continue;
      expect(Number.isInteger(frame.width) && frame.width > 0, id).toBe(true);
    }
  });

  it("UX-561: routes stopped-task previews to t-bg-stopped fixtures while preserving thread-empty", () => {
    expect(catalog["thread-background-stopped"]).toEqual({ route: "#/threads/t-bg-stopped" });
    expect(catalog["thread-background-stopped-many"]).toEqual({ route: "#/threads/t-bg-stopped-many" });
    expect(catalog["thread-background-stopped-narrow"]).toEqual({ route: "#/threads/t-bg-stopped", width: 640 });
    expect(catalog["thread-empty"]).toEqual({ route: "#/threads/t-empty" });
  });

  it("takes each frame's width from the catalog, and the wide window otherwise", () => {
    const shoot = readFileSync(join(web, "tools/pr-preview/shoot.mjs"), "utf8");
    expect(shoot).toMatch(/viewport:\s*\{\s*\.\.\.VIEWPORT,\s*width:\s*frame\.width\s*\?\?/);
  });
});

describe("the comment", () => {
  const url = (rel: string) => `https://x/${rel}?raw=true`;
  const base = { failed: [], unknown: [], over: [], version: "v56", url, runUrl: "https://run", sha: "abcdef1234", error: null };

  it("shows Light first and folds Dark and Dim, with the version and the run link", () => {
    const text = comment({ ...base, units: [{ id: "shell-home", images: { light: "shell-home/light.png", dark: "shell-home/dark.png", dim: "shell-home/dim.png" } }] });
    expect(text.startsWith(MARKER)).toBe(true);
    expect(text).toContain("Frames built @ v56: 1 drawn from the dev-only mock app (fake data, no account), commit `abcdef1`");
    expect(text.indexOf("shell-home/light.png?raw=true")).toBeLessThan(text.indexOf("<details>"));
    expect(text.indexOf("<details>")).toBeLessThan(text.indexOf("shell-home/dark.png?raw=true"));
    expect(text).toContain("shell-home/dim.png?raw=true");
    expect(text).toContain("[this workflow run](https://run)");
  });

  it("says so when a frame could not be drawn, an id is unknown, or the cap was reached", () => {
    const text = comment({ ...base, units: [], failed: ["a"], unknown: ["b"], over: ["c"] });
    expect(text).toContain("Could not draw: `a`");
    expect(text).toContain("Not screens the preview knows: `b`");
    expect(text).toContain("Over the limit of 12, not drawn: `c`");
  });

  it("says so when nothing could be drawn, and never blocks", () => {
    const text = comment({ ...base, units: [], error: "no image was written" });
    expect(text).toContain("The preview could not be built for `abcdef1`: no image was written");
    expect(text).toContain("Nothing is blocked.");
  });

  it("asks for the line without blocking anything", () => {
    expect(ask("missing")).toContain("has no **Frames built** line");
    expect(ask("empty")).toContain("The **Frames built** line is empty");
    expect(ask("missing")).toContain("nothing is blocked");
    expect(ask("missing").startsWith(MARKER)).toBe(true);
  });
});

describe("the workflows", () => {
  const names = ["ui-preview.yml", "ui-preview-cleanup.yml"];

  it("run for pull requests of this repository only, never from a fork, and take no secret", () => {
    for (const name of names) {
      const text = workflow(name);
      expect(text, name).toContain("github.event.pull_request.head.repo.full_name == github.repository");
      expect(text, name).not.toContain("pull_request_target");
      expect(text, name).not.toMatch(/secrets\./);
    }
  });

  it("pin every action to a commit", () => {
    for (const name of names) {
      const uses = [...workflow(name).matchAll(/^\s*-?\s*uses:\s*(\S+)/gm)].map((m) => m[1]!);
      for (const u of uses) expect(u, name).toMatch(/@[0-9a-f]{40}$/);
    }
    expect([...workflow("ui-preview.yml").matchAll(/^\s*-?\s*uses:\s*(\S+)/gm)].length).toBeGreaterThanOrEqual(3);
  });

  it("draw our own app only: nothing reads or publishes the private designs", () => {
    const text = workflow("ui-preview.yml");
    expect(text).not.toMatch(/orbyn-designs|ORBYN_DESIGNS_DIR|ORBYN_DESIGN_FILE|engineer-designs/);
    expect(text).toContain("tools/pr-preview/render.mjs");
    for (const file of readdirSync(join(web, "tools/pr-preview")).filter((f) => f.endsWith(".mjs"))) {
      const source = readFileSync(join(web, "tools/pr-preview", file), "utf8").replace(/\/\/.*$/gm, "");
      expect(source, file).not.toMatch(/orbyn-designs|engineer-designs|ORBYN_DESIGNS_DIR/);
    }
  });

  it("is informational: a failure comments, and nothing makes it a required check", () => {
    const text = workflow("ui-preview.yml");
    expect(text).toContain("Say so when the preview failed");
    expect(text).toContain("Nothing is blocked");
    expect(text).not.toMatch(/^\s*required:/m);
  });

  it("run for a change to web/ and the template, and the cleanup runs when a pull request closes", () => {
    expect(workflow("ui-preview.yml")).toMatch(/paths:\s*\n\s*- web\/\*\*/);
    expect(workflow("ui-preview-cleanup.yml")).toContain("types: [closed]");
  });
});

describe("the pull request template", () => {
  const template = readFileSync(join(repo, ".github/pull_request_template.md"), "utf8");

  it("has the Frames built line, empty, so a bot can ask for it, and the AI usage section stays whole", () => {
    expect(built(template).line).toBe("empty");
    const bare = template.replace(/<!--[\s\S]*?-->/g, "");
    const section = /^## AI usage\s*$([\s\S]*?)(?=^## |$(?![\s\S]))/m.exec(bare)![1]!;
    expect(section).not.toContain("Frames built");
    for (const field of ["Harness and version", "Models", "Effort", "Human role", "Sources"]) expect(section).toContain(`- ${field}:`);
  });
});

describe("dev only", () => {
  const walk = (dir: string): string[] =>
    readdirSync(dir, { withFileTypes: true }).flatMap((entry) => (entry.isDirectory() ? walk(join(dir, entry.name)) : [join(dir, entry.name)]));

  // Reading every source file in `src` (2,614 .ts/.tsx files, 10.4 MB) is disk throughput, not an assertion: cold on a
  // loaded machine it took 21.1 s and warm 0.2 s. It is fixture setup, so it runs once in a hook with 16 reads in
  // flight under a budget measured against that cold read, and the assertion keeps the 5 s per-test deadline.
  const SCAN_BUDGET = 120_000;
  const IN_FLIGHT = 16;
  let importers: string[] = [];

  beforeAll(async () => {
    const queue = walk(join(web, "src")).filter((file) => /\.(ts|tsx)$/.test(file));
    importers = [];
    await Promise.all(Array.from({ length: IN_FLIGHT }, async () => {
      for (let file = queue.pop(); file !== undefined; file = queue.pop()) {
        if (/tools\/pr-preview/.test(await readFile(file, "utf8"))) importers.push(file);
      }
    }));
    importers.sort();
  }, SCAN_BUDGET);

  it("nothing in the app imports the preview tools", () => {
    expect(importers).toEqual([]);
  });
});
