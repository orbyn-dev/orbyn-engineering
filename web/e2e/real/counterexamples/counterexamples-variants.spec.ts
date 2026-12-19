import { expect, test } from "@playwright/test";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { startProject, type Service } from "../service";

const WEB = resolve(import.meta.dirname, "../../..");
const RUNNER = resolve(WEB, "e2e/counterexamples/runner/runner.mjs");
const EVIDENCE = resolve(WEB, "test-results/real-variants");
const VARIANTS = process.env.ORBYN_COUNTEREXAMPLES_VARIANTS;

interface Variant { root: string; orbynd: string; ui: string; commit: string; }

type BuildStamp = { builder: string; treeDigest: string; tree: string; commit: string };

const binaryDigest = (path: string) => createHash("sha256").update(readFileSync(path)).digest("hex");
type Variants = Record<"base" | "a" | "b" | "combined", Variant>;

interface ObservedTree {
  commit: string;
  tree: string;
  treeDigest: string;
  clean: boolean;
  workspace: string;
  binaryDigest: string;
  uiDigest: string;
  buildStamp?: BuildStamp;
}

interface Frame {
  seq: number;
  phase: string;
  selected?: string;
  detail?: string;
  body?: string;
  actions: string[];
  loading: boolean;
  completed: boolean;
}

interface Version {
  variant: string;
  label: string;
  candidateId?: string;
  outcome: string;
  status: string;
  confidence: string;
  violation?: string;
  reason?: string;
  repeats: number;
  failures: number;
  observedTree?: ObservedTree;
  timeline: Frame[];
}

interface Comparison {
  id: string;
  digest: string;
  state: string;
  classification?: string;
  classificationReason?: string;
  interactionClaim: boolean;
  question?: string;
  schedule: { id: number; label: string };
  versions: Version[];
  decision?: {
    outcome: string;
    reason: string;
    question?: {
      target: string;
      first: { label: string; frames: Frame[] };
      second: { label: string; frames: Frame[] };
      difference: { index: number; first?: Frame; second?: Frame };
    };
  };
  answer?: { choice: string; ruleDecisionId?: string; ruleSummary?: string };
  error?: string;
}

interface View {
  comparison: Comparison;
  stale: boolean;
  canChoose: boolean;
  canAcceptBoth: boolean;
  canDefer: boolean;
  canDismiss: boolean;
}

interface ProjectView {
  runner: {
    available: boolean;
    reason?: string;
    capabilities?: {
      name: string;
      version: string;
      supportsVariants: boolean;
      budgetMs: number;
      fixtures?: { fixture: string }[];
    };
  };
}

// Real base/A/B/combined execution: the shipped browser runner serves four distinct git commits
// from their own built UI (person-configured via --variants). Each request runs the real orbynd
// against that variant's built UI in a disposable data directory and returns the observed tree
// identity; this spec asserts those identities, the real loading frames and a chosen fix.
test.describe("Counterexamples real variant runner", () => {
  test.skip(!VARIANTS, "Set ORBYN_COUNTEREXAMPLES_VARIANTS to a four-variant config to run this real-build spec.");
  test.setTimeout(480_000);
  let service: Service;
  let projectId = "";
  let variants: Variants;

  test.beforeAll(async () => {
    if (!VARIANTS) return;
    variants = JSON.parse(readFileSync(VARIANTS, "utf8")) as Variants;
    const started = await startProject({
      forge: true,
      env: {
        ORBYN_COUNTEREXAMPLES_RUNNER: JSON.stringify({
          program: process.execPath,
          args: [RUNNER, "--variants", VARIANTS],
          cwd: WEB,
        }),
      },
    });
    service = started.service;
    const added = await service.api<{ id: string }>("POST", "/api/projects/add", { path: variants.base.root });
    await service.api("POST", `/api/projects/${added.id}/trust`);
    projectId = added.id;
  });

  test.afterAll(async () => {
    await service?.stop();
  });

  test("a real four-version comparison records trees and asks between blank and labelled loading", async () => {
    const project = await service.api<ProjectView>("GET", `/api/crew/projects/${projectId}/counterexamples`);
    expect(project.runner.available, project.runner.reason ?? "").toBe(true);
    expect(project.runner.capabilities?.name).toBe("orbyn-browser-runner");
    expect(project.runner.capabilities?.version).toBe("0.2.0");
    expect(project.runner.capabilities?.supportsVariants).toBe(true);
    // The static calibration fixture cannot be observed per variant; a variant runner does not
    // advertise it, so a comparison on it is refused before execution.
    expect(project.runner.capabilities?.fixtures?.map((one) => one.fixture) ?? []).not.toContain(
      "reviewsSwitchIdentityFixture",
    );

    const scenario = await service.api<{ id: string; digest: string; version: number }>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios`,
      {
        title: "Switching reviews keeps the detail and enabled actions on the selected pull request",
        spec: {
          fixture: "reviewsSwitchIdentity",
          items: [
            { key: "old", label: "#41", title: "First review" },
            { key: "new", label: "#42", title: "Second review" },
          ],
          rule: "identity",
          steps: [
            { kind: "open" },
            { kind: "select", item: "old" },
            { kind: "waitFor", item: "old" },
            { kind: "select", item: "new" },
          ],
          cache: "cold",
        },
      },
    );
    expect(scenario.version).toBe(1);

    const startedAt = Date.now();
    const started = await service.api<View>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/comparisons`,
      {
        scenarioId: scenario.id,
        digest: scenario.digest,
        candidates: [
          {
            id: "bot-a",
            label: "Blank while loading",
            paths: ["web/src/features/pulls/detail/PullDetailParts.tsx"],
            behaviors: ["reviews.identity"],
            revision: variants.a.commit,
          },
          {
            id: "bot-b",
            label: "Keep #41, labelled",
            paths: ["web/src/features/pulls/detail/PullDetailParts.tsx"],
            behaviors: ["reviews.identity"],
            revision: variants.b.commit,
          },
        ],
        // Slow target reply: the previous review (#41) lands first and #42's reply is held, so a
        // real labelled/blank loading window is observed.
        scheduleId: 3,
      },
    );
    expect(started.comparison.state).toBe("running");
    let view = started;
    const deadline = Date.now() + 420_000;
    while (Date.now() < deadline) {
      view = await service.api<View>("GET", `/api/crew/projects/${projectId}/counterexamples/comparisons/${started.comparison.id}`);
      if (view.comparison.state !== "running") break;
      await new Promise((done) => setTimeout(done, 1500));
    }
    const elapsedMs = Date.now() - startedAt;
    const comparison = view.comparison;
    const slots = ["base", "a", "b", "combined"] as const;
    const stamps = Object.fromEntries(slots.map((slot) => [slot, JSON.parse(readFileSync(resolve(variants[slot].ui, ".counterexample-build.json"), "utf8")) as BuildStamp])) as Record<(typeof slots)[number], BuildStamp>;
    for (const slot of slots) expect(stamps[slot].builder.length, `${slot} records its builder`).toBeGreaterThan(0);
    // Record the raw comparison before asserting, so a failure is diagnosable from evidence.
    mkdirSync(EVIDENCE, { recursive: true });
    writeFileSync(
      resolve(EVIDENCE, "observation.json"),
      JSON.stringify({ capturedAt: new Date().toISOString(), elapsedMs, runner: project.runner, variants, stamps, view }, null, 2),
    );
    expect(comparison.state, JSON.stringify({ error: comparison.error, versions: comparison.versions.map((v) => ({ variant: v.variant, outcome: v.outcome, status: v.status, reason: v.reason, tree: v.observedTree?.commit })) })).toBe("awaitingDecision");
    expect(comparison.schedule.label).toContain("slow target");
    expect(comparison.classification).toBe("clean");
    expect(comparison.interactionClaim).toBe(false);
    expect(comparison.versions.map((version) => version.variant)).toEqual(["base", "a", "b", "combined"]);
    expect(comparison.versions.every((version) => version.outcome === "pass" && version.status === "pass")).toBe(true);

    // Real distinct builds: every version identifies its own commit/tree and its configured service
    // binary, so backend-changing candidate variants run their own distinct orbynd binaries.
    const expectedCommits = [variants.base.commit, variants.a.commit, variants.b.commit, variants.combined.commit];
    comparison.versions.forEach((version, index) => {
      const tree = version.observedTree;
      expect(tree, `${version.variant} has an observed tree`).toBeDefined();
      if (!tree) return;
      expect(tree.commit).toBe(expectedCommits[index]);
      expect(tree.clean).toBe(true);
      expect(tree.tree).toMatch(/^[0-9a-f]{40}$/);
      expect(tree.treeDigest).toMatch(/^[0-9a-f]{64}$/);
      const expectedWorkspace = realpathSync(String(variants[(["base", "a", "b", "combined"] as const)[index] ?? "base"].root));
      expect(tree.workspace).toBe(expectedWorkspace);
      const slot = (["base", "a", "b", "combined"] as const)[index] ?? "base";
      expect(tree.binaryDigest).toBe(binaryDigest(variants[slot].orbynd));
      expect(tree.uiDigest).toMatch(/^[0-9a-f]{64}$/);
      // The comparison evidence keeps each variant's original build stamp and builder label.
      expect(tree.buildStamp).toEqual(stamps[slot]);
    });
    const trees = comparison.versions.map((version) => version.observedTree as ObservedTree);
    expect(new Set(trees.map((tree) => tree.commit)).size).toBe(4);
    expect(new Set(trees.map((tree) => tree.treeDigest)).size).toBe(4);
    expect(new Set(trees.map((tree) => tree.tree)).size).toBe(4);
    expect(new Set(trees.map((tree) => tree.workspace)).size).toBe(4);
    // A and B are different built UIs; combined keeps both A and B's resolution.
    expect(trees[1]?.uiDigest).not.toBe(trees[2]?.uiDigest);
    expect(trees[0]?.uiDigest).not.toBe(trees[2]?.uiDigest);

    // Real loading frames. The schedule switches new -> old -> new: each labelled loading shows
    // the previous review (#42 then #41). Base labels the heading only, A is blank, B and combined
    // keep the previous heading and its body with no enabled actions.
    const loading = (index: number) => comparison.versions[index]?.timeline.filter((frame) => frame.loading) ?? [];
    const baseLoading = loading(0);
    const aLoading = loading(1);
    const bLoading = loading(2);
    const combinedLoading = loading(3);
    expect(aLoading.length).toBeGreaterThan(0);
    expect(aLoading.every((frame) => frame.detail === undefined && frame.body === undefined && frame.actions.length === 0)).toBe(true);
    // The new review is the pre-scheduled target and its reply is held for 1.5 s, so every version
    // reliably shows a loading/checking window for it; the earlier switch may be a cache miss or a
    // kept refresh depending on timing, so only the new-review window is required here.
    expect(baseLoading.some((frame) => frame.detail === "new" && frame.body === undefined)).toBe(true);
    expect(baseLoading.every((frame) => frame.body === undefined && frame.actions.length === 0)).toBe(true);
    expect(bLoading.some((frame) => frame.detail === "new" && frame.body === "new" && frame.actions.length === 0)).toBe(true);
    expect(bLoading.every((frame) => frame.actions.length === 0)).toBe(true);
    expect(combinedLoading.some((frame) => frame.detail === "new" && frame.body === "new")).toBe(true);
    expect(combinedLoading.every((frame) => frame.actions.length === 0)).toBe(true);

    // The person is asked only about the two valid fixes, with a real recorded difference.
    expect(comparison.decision?.outcome).toBe("needed");
    const question = comparison.decision?.question;
    expect(question?.target).toBe("new");
    expect(question?.first.label).toBe("Blank while loading");
    expect(question?.second.label).toBe("Keep #41, labelled");
    // A is blank while B labels the previous review; the first difference is a loading frame.
    expect(question?.difference.first?.body).toBeUndefined();
    expect(["old", "new"]).toContain(question?.difference.second?.body);
    expect(question?.difference.second?.detail).toBe(question?.difference.second?.body);
    expect(view.canChoose).toBe(true);

    // Choosing fix 2 records one project rule from the observed difference.
    const decided = await service.api<View>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/comparisons/${comparison.id}/decide`,
      { digest: comparison.digest, choice: "chooseFix2", reason: "Keep the previous review visible while the next loads." },
    );
    expect(decided.comparison.state).toBe("decided");
    expect(decided.comparison.answer?.choice).toBe("chooseFix2");
    expect(decided.comparison.answer?.ruleDecisionId).toBeTruthy();
    expect(decided.comparison.answer?.ruleSummary).toContain("Keep #41, labelled");
    expect(decided.canChoose).toBe(false);

    mkdirSync(EVIDENCE, { recursive: true });
    writeFileSync(
      resolve(EVIDENCE, "evidence.json"),
      JSON.stringify({
        capturedAt: new Date().toISOString(),
        elapsedMs,
        runner: project.runner,
        variants,
        stamps,
        comparison: view,
        decided: decided.comparison,
      }, null, 2),
    );
  });
});
