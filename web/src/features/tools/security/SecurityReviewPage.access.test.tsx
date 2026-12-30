import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, securityApi, type SecurityReviewPreview, type SecurityReviewReport, type SecurityReviewSummary } from "./securityApi";
import { SecurityReviewPage } from "./SecurityReviewPage";
import type { SecurityProjectOption } from "./SecurityReviewStart";

const PROJECTS: SecurityProjectOption[] = [
  { id: "proj-alpha", name: "alpha", trusted: true },
  { id: "proj-beta", name: "beta", trusted: true },
  { id: "proj-untrusted", name: "untrusted", trusted: false },
];

const tick = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });

function makePreview(overrides: Partial<SecurityReviewPreview> = {}): SecurityReviewPreview {
  return {
    project_id: "proj-alpha",
    project_name: "alpha",
    base_ref: "HEAD",
    head_sha: "abc1234567890def",
    available_files: ["src/a.ts", "src/b.ts"],
    selected_files: [],
    omitted_files: [{ path: "assets/logo.bin", reason: "Binary file excluded" }],
    provider_name: "Orbyn Local Static Analyzer",
    model_name: "defensive-static-v1",
    destination_summary: "On-device only",
    retention_terms: "Stored locally for 30 days or until deleted.",
    cost_estimate: null,
    snapshot_digest: "digest-empty",
    ...overrides,
  };
}

function makeReport(overrides: Partial<SecurityReviewReport> = {}): SecurityReviewReport {
  return {
    id: "rep-1",
    project_id: "proj-alpha",
    project_name: "alpha",
    reviewed_head_sha: "abc1234567890def",
    current_head_sha: "abc1234567890def",
    stale: false,
    provider_name: "Orbyn Local Static Analyzer",
    model_name: "defensive-static-v1",
    created_at: "2026-12-14T02:00:00Z",
    retention_days: 30,
    status: "completed",
    reviewed_files: ["src/a.ts"],
    omitted_files: [],
    findings: [],
    summary: "Reviewed 1 selected file.",
    ...overrides,
  };
}

function makeSummary(id: string, sha = "abc1234567890def"): SecurityReviewSummary {
  return { id, project_id: "proj-alpha", reviewed_head_sha: sha, status: "completed", created_at: "2026-12-14T02:00:00Z", finding_count: 1, stale: false };
}

afterEach(() => {
  vi.restoreAllMocks();
  window.location.hash = "";
});

describe("SecurityReviewPage preview access-loss handling (UX-709)", () => {
  it.each([401, 403])("stops preview loop after %i access loss, clears private state, keeps alert visible, and recovers on explicit retry", async (status) => {
    const user = userEvent.setup();
    let denyPreview = false;
    vi.spyOn(securityApi, "listReports").mockResolvedValue([makeSummary("rep-private")]);
    const previewSpy = vi.spyOn(securityApi, "previewScope").mockImplementation(async (_pid, paths) => {
      if (denyPreview) throw new ApiFailure(status === 401 ? "unauthorized" : "forbidden", "Access denied.", status);
      return makePreview({
        selected_files: paths.map((path) => ({ path, redacted_preview: `// ${path}`, redacted_count: 0 })),
        snapshot_digest: `digest-${paths.join(",")}`,
      });
    });

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    expect(await screen.findByRole("button", { name: /abc1234567/i })).toBeInTheDocument();
    expect(await screen.findByLabelText("src/a.ts")).toBeInTheDocument();
    expect(previewSpy).toHaveBeenCalledTimes(1);

    denyPreview = true;
    await user.click(screen.getByLabelText("src/a.ts"));
    expect(await screen.findByRole("alert")).toHaveTextContent("Access to this project is unavailable.");
    expect(previewSpy).toHaveBeenCalledTimes(2);
    expect(screen.getByText("No saved reports yet.")).toBeInTheDocument();
    expect(screen.queryByLabelText("src/a.ts")).toBeNull();
    await tick();
    expect(previewSpy).toHaveBeenCalledTimes(2);

    await user.click(screen.getByRole("button", { name: "Refresh scope" }));
    await waitFor(() => expect(previewSpy).toHaveBeenCalledTimes(3));
    expect(previewSpy).toHaveBeenLastCalledWith("proj-alpha", [], expect.any(AbortSignal));
    expect(await screen.findByRole("alert")).toHaveTextContent("Access to this project is unavailable.");
    await tick();
    expect(previewSpy).toHaveBeenCalledTimes(3);

    denyPreview = false;
    await user.click(screen.getByRole("button", { name: "Refresh scope" }));
    expect(await screen.findByLabelText("src/a.ts")).toBeInTheDocument();
    expect(screen.getByLabelText("src/a.ts")).not.toBeChecked();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(previewSpy).toHaveBeenCalledTimes(4);
  });

  it.each([401, 403])("suspends preview on initial %i across stable re-renders and recovers on project or trust change", async (status) => {
    const user = userEvent.setup();
    let denyAlpha = true;
    vi.spyOn(securityApi, "listReports").mockResolvedValue([]);
    const previewSpy = vi.spyOn(securityApi, "previewScope").mockImplementation(async (projectId) => {
      if (projectId === "proj-alpha" && denyAlpha) throw new ApiFailure(status === 401 ? "unauthorized" : "forbidden", "Access denied.", status);
      return makePreview({ project_id: projectId, project_name: projectId === "proj-alpha" ? "alpha" : "beta", available_files: projectId === "proj-alpha" ? ["src/a.ts"] : ["src/beta.ts"] });
    });

    const { rerender } = render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Access to this project is unavailable.");
    expect(previewSpy).toHaveBeenCalledTimes(1);

    rerender(<SecurityReviewPage projects={PROJECTS.map((project) => ({ ...project }))} initialProjectId="proj-alpha" />);
    await tick();
    expect(previewSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("alert")).toHaveTextContent("Access to this project is unavailable.");

    await user.click(screen.getByLabelText("Project"));
    await user.click(screen.getByRole("option", { name: "beta" }));
    expect(await screen.findByLabelText("src/beta.ts")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();

    denyAlpha = false;
    await user.click(screen.getByLabelText("Project"));
    await user.click(screen.getByRole("option", { name: "alpha" }));
    expect(await screen.findByLabelText("src/a.ts")).toBeInTheDocument();

    denyAlpha = true;
    await user.click(screen.getByRole("button", { name: "Refresh scope" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Access to this project is unavailable.");
    const countBeforeTrustToggle = previewSpy.mock.calls.length;

    rerender(<SecurityReviewPage projects={PROJECTS.map((p) => (p.id === "proj-alpha" ? { ...p, trusted: false } : p))} initialProjectId="proj-alpha" />);
    expect(await screen.findByText(/Project is untrusted/i)).toBeInTheDocument();
    expect(previewSpy).toHaveBeenCalledTimes(countBeforeTrustToggle);

    denyAlpha = false;
    rerender(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    expect(await screen.findByLabelText("src/a.ts")).toBeInTheDocument();
    expect(previewSpy).toHaveBeenCalledTimes(countBeforeTrustToggle + 1);
  });

  it.each([401, 403])("stops loading and preserves alert if listReports returns %i while preview is in flight", async (status) => {
    const user = userEvent.setup();
    let previewSignal: AbortSignal | undefined;
    let rejectList!: (error: unknown) => void;
    vi.spyOn(securityApi, "listReports").mockImplementation(() => new Promise((_resolve, reject) => { rejectList = reject; }));
    const previewSpy = vi.spyOn(securityApi, "previewScope").mockImplementation((_pid, _paths, signal) => {
      previewSignal = signal;
      return new Promise(() => undefined);
    });

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    await waitFor(() => expect(previewSignal).toBeDefined());
    await act(async () => {
      rejectList(new ApiFailure(status === 401 ? "unauthorized" : "forbidden", "Access denied.", status));
      await Promise.resolve();
    });

    expect(previewSignal?.aborted).toBe(true);
    expect(await screen.findByRole("alert")).toHaveTextContent("Access to this project is unavailable.");
    expect(screen.getByRole("button", { name: "Refresh scope" })).not.toBeDisabled();

    previewSpy.mockResolvedValueOnce(makePreview());
    await user.click(screen.getByRole("button", { name: "Refresh scope" }));
    expect(await screen.findByLabelText("src/a.ts")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it.each([401, 403])("clears state on startReview %i without leaving a stale submitError after authorized retry", async (status) => {
    const user = userEvent.setup();
    vi.spyOn(securityApi, "listReports").mockResolvedValue([]);
    const previewSpy = vi.spyOn(securityApi, "previewScope").mockImplementation(async (_pid, paths) =>
      makePreview({
        selected_files: paths.map((path) => ({ path, redacted_preview: `// ${path}`, redacted_count: 0 })),
        snapshot_digest: `digest-${paths.join(",")}`,
      }),
    );
    vi.spyOn(securityApi, "startReview").mockRejectedValueOnce(new ApiFailure(status === 401 ? "unauthorized" : "forbidden", "Access denied.", status));

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    await user.click(await screen.findByLabelText("src/a.ts"));
    const confirmBox = await screen.findByRole("checkbox", { name: /I confirm/i });
    await waitFor(() => expect(confirmBox).not.toBeDisabled());
    await user.click(confirmBox);
    await user.click(screen.getByRole("button", { name: "Request private review" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Access to this project was revoked.");
    const callsAfterRevoke = previewSpy.mock.calls.length;
    await tick();
    expect(previewSpy).toHaveBeenCalledTimes(callsAfterRevoke);

    await user.click(screen.getByRole("button", { name: "Refresh scope" }));
    expect(await screen.findByLabelText("src/a.ts")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
    await user.click(screen.getByLabelText("src/a.ts"));
    expect(await screen.findByText("// src/a.ts")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it.each([401, 403])("exits active report view on getReport %i instead of spinning on Opening report and recovers on retry", async (status) => {
    const user = userEvent.setup();
    vi.spyOn(securityApi, "listReports").mockResolvedValue([makeSummary("rep-1", "1111111111aaaaaa"), makeSummary("rep-2", "2222222222bbbbbb")]);
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());
    vi.spyOn(securityApi, "getReport")
      .mockResolvedValueOnce(makeReport({ id: "rep-1" }))
      .mockRejectedValueOnce(new ApiFailure(status === 401 ? "unauthorized" : "forbidden", "Access denied.", status));

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    await user.click(await screen.findByRole("button", { name: /1111111111/i }));
    expect(await screen.findByRole("heading", { name: "Private review report" })).toBeInTheDocument();
    expect(window.location.hash).toBe("#/security-review/rep-1");

    await user.click(screen.getByRole("button", { name: /2222222222/i }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Access to this project is unavailable.");
    expect(screen.queryByText("Opening report")).toBeNull();
    expect(window.location.hash).toBe("#/security-review");
    expect(screen.getByText("No saved reports yet.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Refresh scope" }));
    expect(await screen.findByLabelText("src/a.ts")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("preserves 500 preview error message without looping and allows manual refresh recovery", async () => {
    const user = userEvent.setup();
    vi.spyOn(securityApi, "listReports").mockResolvedValue([]);
    const previewSpy = vi.spyOn(securityApi, "previewScope")
      .mockRejectedValueOnce(new ApiFailure("internal", "Preview service unavailable.", 500))
      .mockResolvedValueOnce(makePreview());

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Preview service unavailable.");
    await tick();
    expect(previewSpy).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole("button", { name: "Refresh scope" }));
    expect(await screen.findByLabelText("src/a.ts")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(previewSpy).toHaveBeenCalledTimes(2);
  });

  it("aborts in-flight preview and list requests on unmount without late state updates", async () => {
    let previewSignal: AbortSignal | undefined;
    let listSignal: AbortSignal | undefined;
    let rejectPreview!: (error: unknown) => void;
    vi.spyOn(securityApi, "listReports").mockImplementation((_pid, signal) => { listSignal = signal; return new Promise(() => undefined); });
    vi.spyOn(securityApi, "previewScope").mockImplementation((_pid, _paths, signal) => {
      previewSignal = signal;
      return new Promise((_resolve, reject) => { rejectPreview = reject; });
    });

    const { unmount } = render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    await waitFor(() => { expect(previewSignal).toBeDefined(); expect(listSignal).toBeDefined(); });
    expect(previewSignal?.aborted).toBe(false);
    expect(listSignal?.aborted).toBe(false);

    unmount();
    expect(previewSignal?.aborted).toBe(true);
    expect(listSignal?.aborted).toBe(true);
    await act(async () => { rejectPreview(new DOMException("Aborted", "AbortError")); await Promise.resolve(); });
  });
});
