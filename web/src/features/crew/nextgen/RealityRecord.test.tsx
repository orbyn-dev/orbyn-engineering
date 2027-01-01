import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { CrewRealityRun } from "../../../generated/CrewRealityRun";
import { RecordDestination } from "./ActivityRecords";
import { RealityCompareCard } from "./RealityCompareCard";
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
    expect(screen.getByText("Comparison queued · Waiting for measurements")).toBeVisible();
    expect(screen.queryByText("Comparison running")).toBeNull();
    expect(screen.getByText(/indicates no measurement or gate result/)).toBeVisible();
    rerender(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [run("running")] }} write={write} busy={false} />);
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

  it("UX-502: moves focus to the binding confirmation after busy bind, restores on refusal, and preserves deliberate navigation", async () => {
    const user = userEvent.setup();
    const proposed = run("proposed");
    let resolveBind!: (value: unknown) => void;
    let rejectBind!: (reason: unknown) => void;
    let bindCalls = 0;
    vi.spyOn(client, "request").mockImplementation((async (method: string, path: string) => {
      if (method === "GET" && path === "/api/crew/projects/p1/reality") return { projectId: "p1", runs: [proposed] };
      if (method === "POST" && path.endsWith("/bind")) {
        bindCalls += 1;
        return new Promise((resolve, reject) => { resolveBind = resolve; rejectBind = reject; });
      }
      throw new Error(`unexpected ${method} ${path}`);
    }) as never);

    render(<RecordDestination projectId="p1" destination="compare" onBack={vi.fn()} />);
    await screen.findByText("Comparison queued · Waiting for measurements");
    await user.click(screen.getByText("Bind and import Counterexamples measurements"));
    await user.type(screen.getByLabelText("Comparison ID"), "cmp-42");
    await user.type(screen.getByLabelText("Comparison candidate ID for Candidate A"), "cmp-a");
    await user.type(screen.getByLabelText("Comparison candidate ID for Candidate B"), "cmp-b");

    const dropFocusToBody = () => {
      document.body.tabIndex = -1;
      document.body.focus();
      document.body.removeAttribute("tabindex");
    };
    const bindBtn = screen.getByRole("button", { name: "Bind comparison" });
    bindBtn.focus();
    await user.click(bindBtn);
    expect(bindBtn).toBeDisabled();
    fireEvent.submit(screen.getByRole("form", { name: /Bind comparison to/ }));
    expect(bindCalls).toBe(1);
    // Simulate real-browser focus loss to BODY when a focused button becomes disabled.
    dropFocusToBody();
    expect(document.activeElement).toBe(document.body);

    await act(async () => {
      resolveBind({ comparisonId: "cmp-42", realityRunId: "real-1", state: "bound", bindingDigest: "a".repeat(64), updatedAt: TS });
    });
    const status = await screen.findByRole("status", { name: "Reality binding" });
    await waitFor(() => expect(status).toHaveFocus());

    // Refusal restores focus to Bind comparison and keeps inputs intact.
    bindBtn.focus();
    await user.click(bindBtn);
    dropFocusToBody();
    await act(async () => { rejectBind(new Error("mismatch")); });
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not update compare evidence.");
    await waitFor(() => expect(bindBtn).toHaveFocus());
    expect(screen.getByLabelText("Comparison ID")).toHaveValue("cmp-42");

    // Deliberate focus movement while bind is pending must not be overridden.
    bindBtn.focus();
    await user.click(bindBtn);
    const importId = screen.getByLabelText("Bound comparison ID");
    importId.focus();
    await act(async () => {
      resolveBind({ comparisonId: "cmp-42", realityRunId: "real-1", state: "bound", bindingDigest: "c".repeat(64), updatedAt: TS });
    });
    await waitFor(() => expect(bindBtn).toBeEnabled());
    expect(importId).toHaveFocus();
  });

  it("UX-529: keeps focus on Inspect during held load, success, 404 failure, Retry, and respects deliberate Tab", async () => {
    const user = userEvent.setup();
    const compared = run("compared");
    const fresh = { ...compared, candidates: compared.candidates.map((c) => ({ ...c, evidenceUri: "artifact://held" })) };
    let finishGet!: (value: CrewRealityRun) => void;
    let failGet!: (reason: unknown) => void;
    let getRunCalls = 0;
    vi.spyOn(client, "request").mockImplementation((async (method: string, path: string) => {
      if (method === "GET" && path === "/api/crew/projects/p1/reality") return { projectId: "p1", runs: [compared] };
      if (method === "GET" && path === "/api/crew/projects/p1/reality/real-1") {
        getRunCalls += 1;
        return new Promise<CrewRealityRun>((resolve, reject) => { finishGet = resolve; failGet = reject; });
      }
      throw new Error(`unexpected ${method} ${path}`);
    }) as never);

    render(<RecordDestination projectId="p1" destination="compare" onBack={vi.fn()} />);
    const inspectA = await screen.findByRole("button", { name: "Inspect Candidate A" });
    const inspectB = screen.getByRole("button", { name: "Inspect Candidate B" });

    inspectA.focus();
    fireEvent.click(inspectA);
    fireEvent.click(inspectA);
    expect(getRunCalls).toBe(1);
    expect(inspectA).toHaveFocus();
    expect(inspectA).toHaveAttribute("aria-busy", "true");
    expect(inspectA).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("region", { name: "Inspected candidate Candidate A" })).toHaveAttribute("aria-busy", "true");
    await user.click(inspectA);
    expect(getRunCalls).toBe(1);

    await act(async () => { finishGet(fresh); });
    expect(await screen.findByRole("region", { name: "Inspected candidate Candidate A" })).toHaveTextContent("artifact://held");
    expect(inspectA).toHaveFocus();

    // 404 failure keeps focus on Inspect B; Retry moves focus cleanly off the unmounting alert.
    inspectB.focus();
    await user.click(inspectB);
    expect(inspectB).toHaveFocus();
    await act(async () => { failGet(new Error("404")); });
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not update compare evidence.");
    expect(inspectB).toHaveFocus();
    const retry = screen.getByRole("button", { name: "Retry" });
    retry.focus();
    await user.click(retry);
    expect(screen.getByRole("button", { name: "Back to Activity" })).toHaveFocus();

    // Deliberate navigation while loading is preserved.
    inspectA.focus();
    await user.click(inspectA);
    inspectB.focus();
    await act(async () => { finishGet(fresh); });
    await waitFor(() => expect(inspectA).not.toHaveAttribute("aria-busy"));
    expect(inspectB).toHaveFocus();
  });

  it("UX-549 & UX-551: explains gate-profile omission prerequisites and honest owner-decision next steps", async () => {
    const user = userEvent.setup();
    const write = (action: () => Promise<unknown>) => { void action(); };
    const { rerender, container } = render(
      <RealityRecords projectId="p1" data={{ projectId: "p1", runs: [run("proposed")] }} write={write} busy={false} />,
    );
    await user.click(screen.getByText("Bind and import Counterexamples measurements"));
    const profileField = screen.getByLabelText("Independent gate profile JSON (optional)");
    expect(profileField).toHaveAccessibleDescription(/Leave blank only if every mapped candidate already has verified gate results/i);
    expect(profileField).toHaveAccessibleDescription(/provide a gate profile JSON/i);

    rerender(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [run("compared")] }} write={write} busy={false} />);
    expect(screen.getByText(/No single candidate was singled out by the comparison rules/)).toBeVisible();
    expect(screen.getByText(/use Inspect below to review/)).toBeVisible();
    expect(screen.getByText(/adopt or merge your chosen branch in Git or your pull-request workflow/)).toBeVisible();
    expect(container.textContent).not.toMatch(/AI recommended|Best pick|Auto-selected winner|AI preference/i);

    rerender(
      <RealityRecords
        projectId="p1"
        data={{ projectId: "p1", runs: [{ ...run("compared"), winningCandidateId: "cand-0" }] }}
        write={write}
        busy={false}
      />,
    );
    expect(screen.getByText(/The deterministic comparison rules singled out/)).toHaveTextContent("Candidate A");
    expect(screen.getByText(/never selects or merges a candidate branch automatically/)).toBeVisible();

    rerender(<RealityCompareCard run={run("compared")} />);
    expect(screen.queryByText(/use Inspect below/)).toBeNull();
    expect(screen.getByText(/Next step: review each candidate’s branch/)).toBeVisible();
  });

  it.each([
    { label: "empty string", value: "", mode: "omit" as const },
    { label: "whitespace only", value: "  ", mode: "omit" as const },
    { label: "valid object", value: '{"unmetered":true}', mode: "object" as const },
    { label: "boolean false", value: "false", mode: "reject" as const },
    { label: "null literal", value: "null", mode: "reject" as const },
    { label: "zero scalar", value: "0", mode: "reject" as const },
    { label: "non-zero number", value: "123", mode: "reject" as const },
    { label: "empty JSON string", value: '""', mode: "reject" as const },
    { label: "non-empty JSON string", value: '"str"', mode: "reject" as const },
    { label: "boolean true", value: "true", mode: "reject" as const },
    { label: "array literal", value: "[]", mode: "reject" as const },
    { label: "malformed JSON", value: "{", mode: "reject" as const },
  ])("UX-988: handles gate profile input ($label)", async ({ value, mode }) => {
    const user = userEvent.setup();
    const request = vi.spyOn(client, "request").mockResolvedValue(run("compared"));
    const write = (action: () => Promise<unknown>) => { void action(); };
    render(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [run("proposed")] }} write={write} busy={false} />);
    await user.click(screen.getByText("Bind and import Counterexamples measurements"));
    await user.type(screen.getByLabelText("Bound comparison ID"), "cmp-1");
    const profileField = screen.getByLabelText("Independent gate profile JSON (optional)");
    fireEvent.change(profileField, { target: { value } });
    await user.click(screen.getByRole("button", { name: "Import measurements" }));

    if (mode === "reject") {
      const expectedError = value === "{" ? "Gate profile must be valid JSON." : "Gate profile must be a JSON object.";
      expect(request).not.toHaveBeenCalled();
      expect(screen.getByRole("alert")).toHaveTextContent(expectedError);
      expect(profileField).toHaveAttribute("aria-invalid", "true");
      expect(profileField).toHaveAccessibleDescription(new RegExp(expectedError.replace(".", "\\.")));
      expect(profileField).toHaveValue(value);
      return;
    }

    await waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(profileField).not.toHaveAttribute("aria-invalid");
    if (mode === "omit") {
      expect(request).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/reality/real-1/import", {
        comparisonId: "cmp-1",
      });
      expect(request.mock.calls[0]?.[2]).not.toHaveProperty("gateProfile");
    } else {
      expect(request).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/reality/real-1/import", {
        comparisonId: "cmp-1",
        gateProfile: { unmetered: true },
      });
    }
  });

  it("UX-988: clears gate profile error on edit and submits valid replacement", async () => {
    const user = userEvent.setup();
    const request = vi.spyOn(client, "request").mockResolvedValue(run("compared"));
    const write = (action: () => Promise<unknown>) => { void action(); };
    render(<RealityRecords projectId="p1" data={{ projectId: "p1", runs: [run("proposed")] }} write={write} busy={false} />);
    await user.click(screen.getByText("Bind and import Counterexamples measurements"));
    await user.type(screen.getByLabelText("Bound comparison ID"), "cmp-1");
    const profileField = screen.getByLabelText("Independent gate profile JSON (optional)");

    fireEvent.change(profileField, { target: { value: "false" } });
    await user.click(screen.getByRole("button", { name: "Import measurements" }));
    expect(request).not.toHaveBeenCalled();
    expect(screen.getByRole("alert")).toHaveTextContent("Gate profile must be a JSON object.");
    expect(profileField).toHaveAttribute("aria-invalid", "true");
    expect(profileField).toHaveAccessibleDescription(/Gate profile must be a JSON object\./);

    fireEvent.change(profileField, { target: { value: '{"unmetered":true}' } });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(profileField).not.toHaveAttribute("aria-invalid");
    expect(profileField).toHaveAccessibleDescription(
      /^Leave blank only if every mapped candidate already has verified gate results for this binding\. Otherwise provide a gate profile JSON to run independent checks before import\.$/,
    );

    await user.click(screen.getByRole("button", { name: "Import measurements" }));
    await waitFor(() => expect(request).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(profileField).not.toHaveAttribute("aria-invalid");
    expect(request).toHaveBeenCalledWith("POST", "/api/crew/projects/p1/reality/real-1/import", {
      comparisonId: "cmp-1",
      gateProfile: { unmetered: true },
    });
  });
});