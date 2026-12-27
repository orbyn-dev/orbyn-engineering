import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { CrewRealityRun } from "../../../generated/CrewRealityRun";
import { RealityRecords } from "./RealityRecord";

afterEach(() => { vi.restoreAllMocks(); });
const TS = "2026-12-14T06:00:00Z";

const run = (status: CrewRealityRun["status"]): CrewRealityRun => ({
  id: "real-1", projectId: "p1", title: "Theme persistence",
  requirement: "Preserve explicit themes across offline restarts.", baseRevision: "a64ec80c",
  fixtureDigest: "sha256:fixture", criteria: { requireOfflineCompatible: false, requireAccessibilityPassed: false },
  timeBudgetSecs: 600, spendBudgetCents: 0, status, tradeOffSummary: "",
  createdBy: "person", createdAt: TS, updatedAt: TS,
  candidates: ["Candidate A", "Candidate B"].map((label, index) => ({
    id: `cand-${index}`, runId: "real-1", projectId: "p1", label, worktreeBranch: `reality/${index}`,
    status: status === "proposed" ? "queued" : "passed",
    functionalPassed: status !== "proposed", existingTestsPassed: status !== "proposed",
    migrationCompatible: status !== "proposed", securityPassed: status !== "proposed", metrics: {}, createdAt: TS, updatedAt: TS,
  })),
});

describe("RealityRecord controls", () => {
  it("opens the start form and posts the typed run request", async () => {
    const user = userEvent.setup();
    const request = vi.spyOn(client, "request").mockResolvedValue({});
    const write = (action: () => Promise<unknown>) => { void action(); };
    render(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [] }} write={write} busy={false} />);
    await user.click(screen.getByRole("button", { name: "Start comparison" }));
    await user.type(screen.getByLabelText("Title"), "Index comparison");
    await user.type(screen.getByLabelText("Requirement"), "Find rows faster");
    await user.type(screen.getByLabelText("Base revision"), "abc123");
    await user.type(screen.getByLabelText("Fixture digest"), "fixture-d");
    await user.type(screen.getByLabelText("Candidate 1 label"), "BTree");
    await user.type(screen.getByLabelText("Candidate 1 branch"), "reality/btree");
    await user.type(screen.getByLabelText("Candidate 2 label"), "Hash");
    await user.type(screen.getByLabelText("Candidate 2 branch"), "reality/hash");
    await user.click(screen.getByRole("button", { name: "Start run" }));
    await waitFor(() => expect(request).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/reality", expect.objectContaining({
      title: "Index comparison", requirement: "Find rows faster", baseRevision: "abc123", fixtureDigest: "fixture-d",
      candidates: [
        { label: "BTree", worktreeBranch: "reality/btree" },
        { label: "Hash", worktreeBranch: "reality/hash" },
      ],
    })));
  });

  it("binds a comparison, surfaces the binding summary and imports measurements", async () => {
    const user = userEvent.setup();
    const proposed = run("proposed");
    const request = vi.spyOn(client, "request").mockImplementation((async (method: string, path: string) => {
      if (path.endsWith("/bind")) return { comparisonId: "cmp-1", realityRunId: "real-1", state: "bound", bindingDigest: "b".repeat(64), updatedAt: TS };
      if (path.endsWith("/import")) return run("compared");
      return method === "GET" ? proposed : {};
    }) as never);
    const write = (action: () => Promise<unknown>) => { void action(); };
    render(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [proposed] }} write={write} busy={false} />);
    await user.click(screen.getByText("Bind and import Counterexamples measurements"));
    await user.type(screen.getByLabelText("Comparison ID"), "cmp-1");
    await user.type(screen.getByLabelText("Comparison candidate ID for Candidate A"), "cmp-a");
    await user.type(screen.getByLabelText("Comparison candidate ID for Candidate B"), "cmp-b");
    await user.click(screen.getByRole("button", { name: "Bind comparison" }));
    await waitFor(() => expect(request).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/reality/real-1/bind", {
      comparisonId: "cmp-1", candidateMap: [
        { comparisonCandidateId: "cmp-a", realityCandidateId: "cand-0" },
        { comparisonCandidateId: "cmp-b", realityCandidateId: "cand-1" },
      ],
    }));
    expect(await screen.findByRole("status", { name: "Reality binding" })).toHaveTextContent("Bound comparison cmp-1 · bound");
    await user.type(screen.getByLabelText("Bound comparison ID"), "cmp-1");
    fireEvent.change(screen.getByLabelText("Independent gate profile JSON (optional)"), { target: { value: '{"unmetered":true}' } });
    await user.click(screen.getByRole("button", { name: "Import measurements" }));
    await waitFor(() => expect(request).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/reality/real-1/import", {
      comparisonId: "cmp-1", gateProfile: { unmetered: true },
    }));
  });

  it("inspects a candidate through getRealityRun", async () => {
    const user = userEvent.setup();
    const compared = run("compared");
    const fresh = { ...compared, candidates: compared.candidates.map((candidate) => ({ ...candidate, evidenceUri: "artifact://fresh" })) };
    const request = vi.spyOn(client, "request").mockResolvedValue(fresh);
    const write = (action: () => Promise<unknown>) => { void action(); };
    render(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [compared] }} write={write} busy={false} />);
    await user.click(screen.getByRole("button", { name: "Inspect Candidate A" }));
    await waitFor(() => expect(request).toHaveBeenCalledWith("GET", "/api/crew/projects/p1/reality/real-1", undefined, undefined));
    expect(await screen.findByRole("region", { name: "Inspected candidate Candidate A" })).toHaveTextContent("artifact://fresh");
  });

  it("reflects updated run props for the same run id instead of shadowing them with stale inspected state", () => {
    const write = (action: () => Promise<unknown>) => { void action(); };
    const { rerender } = render(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [run("proposed")] }} write={write} busy={false} />);
    expect(screen.getByText("Comparison running")).toBeVisible();
    rerender(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [run("cancelled")] }} write={write} busy={false} />);
    expect(screen.getByText("Comparison cancelled")).toBeVisible();
    expect(screen.queryByText("Bind and import Counterexamples measurements")).toBeNull();
  });

  it("keeps start-form values open when the async write fails and resets only after it succeeds", async () => {
    const user = userEvent.setup();
    vi.spyOn(client, "request").mockResolvedValue({});
    const write = vi.fn<(action: () => Promise<unknown>) => Promise<boolean>>()
      .mockResolvedValueOnce(false)
      .mockResolvedValueOnce(true);
    render(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [] }} write={write} busy={false} />);
    await user.click(screen.getByRole("button", { name: "Start comparison" }));
    await user.type(screen.getByLabelText("Title"), "Index comparison");
    await user.type(screen.getByLabelText("Requirement"), "Find rows faster");
    await user.type(screen.getByLabelText("Base revision"), "abc123");
    await user.type(screen.getByLabelText("Fixture digest"), "fixture-d");
    await user.type(screen.getByLabelText("Candidate 1 label"), "BTree");
    await user.type(screen.getByLabelText("Candidate 1 branch"), "reality/btree");
    await user.type(screen.getByLabelText("Candidate 2 label"), "Hash");
    await user.type(screen.getByLabelText("Candidate 2 branch"), "reality/hash");

    await user.click(screen.getByRole("button", { name: "Start run" }));
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    expect(screen.getByLabelText("Title")).toHaveValue("Index comparison");
    expect(screen.getByLabelText("Candidate 1 branch")).toHaveValue("reality/btree");

    await user.click(screen.getByRole("button", { name: "Start run" }));
    await waitFor(() => expect(screen.queryByRole("form", { name: "Start a Parallel Reality run" })).toBeNull());
  });

  it("blocks duplicate same-tick submits and ignores stale resolution after close and reopen", async () => {
    const user = userEvent.setup();
    vi.spyOn(client, "request").mockResolvedValue({});
    let finishFirst!: (ok: boolean) => void;
    const write = vi.fn<(action: () => Promise<unknown>) => Promise<boolean>>(
      () => new Promise<boolean>((resolve) => { finishFirst = resolve; }),
    );
    render(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [] }} write={write} busy={false} />);
    await user.click(screen.getByRole("button", { name: "Start comparison" }));
    const form = screen.getByRole("form", { name: "Start a Parallel Reality run" });
    fireEvent.submit(form);
    fireEvent.submit(form);
    expect(write).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole("button", { name: "Close" }));
    await user.click(screen.getByRole("button", { name: "Start comparison" }));
    await user.type(screen.getByLabelText("Title"), "Fresh draft");
    finishFirst(true);
    await waitFor(() => expect(screen.getByRole("form", { name: "Start a Parallel Reality run" })).toBeVisible());
    expect(screen.getByLabelText("Title")).toHaveValue("Fresh draft");
  });
});