import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock, issueFixtures } from "../../../mock/issues";
import { ApiFailure } from "../../api/client";
import type { Project, Thread } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import { setIssuesApi } from "./api";
import type { IssueDetail, IssueMatchResult } from "./contract";
import { StartThreadDialog } from "./linking/StartThreadDialog";
import { RelatedIssuesSection } from "./matching/RelatedIssuesSection";
import { resetIssueLinks } from "./model/links";

const project = { id: "p1", name: "orbyn-engineering", path: "/work/orbyn" } as Project;
const thread1 = {
  id: "thread-1",
  project_id: "p1",
  title: "Investigate 409 repo_untrusted",
  engine: "claude",
  model: null,
  cwd: "/",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  created_at: "2026-12-01T00:00:00Z",
  updated_at: "2026-12-10T00:00:00Z",
} as Thread;

function detailOf(overrides: Partial<IssueDetail> = {}): IssueDetail {
  const base = issueFixtures()[0]!;
  return {
    ...base,
    body: "Fails with 409 repo_untrusted",
    comments: [],
    linked_pull_requests: [],
    linked_threads: [],
    ...overrides,
  };
}

function matchResultOf(source: IssueDetail, overrides: Partial<IssueMatchResult> = {}): IssueMatchResult {
  const cand1 = issueFixtures()[1]!;
  const cand2 = issueFixtures()[2]!;
  return {
    source: { tracker: source.tracker, scope: source.scope, key: source.key },
    source_updated_at: source.updated_at,
    checked_at: "2026-12-12T00:00:00Z",
    candidates: [
      {
        issue: cand1,
        confidence: "high",
        score: 78,
        reasons: [{ kind: "error_identifier", label: "Matching error identifier", evidence: "409 repo_untrusted" }],
        conflicts: [],
        linked_threads: ["thread-1"],
      },
      {
        issue: cand2,
        confidence: "weak",
        score: 12,
        reasons: [{ kind: "lexical", label: "Similar wording", evidence: "settings, reload" }],
        conflicts: ["Different error identifier (409 repo_untrusted vs ECONNREFUSED)"],
        linked_threads: [],
      },
    ],
    dismissed_count: 0,
    missing_details: ["No version or platform/OS details found."],
    coverage: { status: "complete", candidates_examined: 7, failed: [], note: null },
    ...overrides,
  };
}

beforeEach(() => {
  resetIssueLinks();
  window.location.hash = "";
  useWorkspace.setState({
    projects: { data: [project], error: null, loading: false },
    threads: { "thread-1": thread1 },
  });
});

afterEach(() => {
  setIssuesApi(null);
  vi.restoreAllMocks();
});

it("displays matches on demand with confidence, reasons, conflicts, missing details, and linked threads", async () => {
  const source = detailOf();
  const mock = createIssuesMock();
  const matchesSpy = vi.fn(async () => matchResultOf(source));
  setIssuesApi({ ...mock, matches: matchesSpy });

  const user = userEvent.setup();
  render(<RelatedIssuesSection issue={source} />);

  // Never runs automatically before user asks.
  expect(matchesSpy).not.toHaveBeenCalled();

  await user.click(screen.getByRole("button", { name: "Check related investigations" }));

  const region = screen.getByRole("group", { name: "Related investigations" });
  expect(await within(region).findByText(/#409 Project icon picker is not reachable by keyboard/)).toBeVisible();
  expect(within(region).getByText("High match")).toBeVisible();
  expect(within(region).getByText("409 repo_untrusted")).toBeVisible();
  expect(within(region).getByText(/Conflict: Different error identifier/)).toBeVisible();
  expect(within(region).getByText(/Missing details on this issue:/)).toBeVisible();
  expect(within(region).getByRole("link", { name: /Open thread: Investigate 409 repo_untrusted/ })).toHaveAttribute("href", "#/threads/thread-1");
  expect(within(region).getAllByRole("link", { name: "Open issue" })[0]).toHaveAttribute(
    "href",
    "#/issues/github/orbyn-dev%2Forbyn-engineering/409",
  );
});

it("dismisses a candidate locally inside StartThreadDialog without clearing draft edits", async () => {
  const source = detailOf();
  const mock = createIssuesMock();
  const dismissSpy = vi.fn(async () => undefined);
  const matchesSpy = vi.fn(async () => matchResultOf(source));
  setIssuesApi({ ...mock, matches: matchesSpy, dismissMatch: dismissSpy });

  const user = userEvent.setup();
  render(<StartThreadDialog issue={source} onClose={() => undefined} />);

  const textbox = await screen.findByRole("textbox", { name: "First message" }) as HTMLTextAreaElement;
  await waitFor(() => expect(textbox).not.toHaveAttribute("readonly"));
  await user.clear(textbox);
  await user.type(textbox, "Custom investigation draft kept intact");

  await user.click(screen.getByRole("button", { name: "Check related investigations" }));
  expect(await screen.findByText(/#409 Project icon picker/)).toBeVisible();

  const dismissButtons = screen.getAllByRole("button", { name: "Dismiss" });
  await user.click(dismissButtons[0]!);

  await waitFor(() => expect(screen.queryByText(/#409 Project icon picker/)).toBeNull());
  expect(dismissSpy).toHaveBeenCalledTimes(1);
  expect(textbox.value).toBe("Custom investigation draft kept intact");
});

it("rejects stale async match responses after navigating to a different issue or updated revision", async () => {
  const first = detailOf({ key: "412", updated_at: "2026-12-01T00:00:00Z" });
  const second = detailOf({ key: "405", title: "Usage cost filters reset on reload", updated_at: "2026-12-05T00:00:00Z" });

  let resolveFirst!: (val: IssueMatchResult) => void;
  const mock = createIssuesMock();
  const matchesSpy = vi.fn(
    () => new Promise<IssueMatchResult>((resolve) => {
      resolveFirst = resolve;
    }),
  );
  setIssuesApi({ ...mock, matches: matchesSpy });

  const user = userEvent.setup();
  const { rerender } = render(<RelatedIssuesSection issue={first} />);
  await user.click(screen.getByRole("button", { name: "Check related investigations" }));

  // Navigate to second issue before first request resolves.
  rerender(<RelatedIssuesSection issue={second} />);

  await act(async () => {
    resolveFirst(matchResultOf(first));
    await Promise.resolve();
  });

  // Stale result from #412 must never appear on #405.
  expect(screen.queryByText(/#409 Project icon picker/)).toBeNull();
  expect(screen.getByRole("button", { name: "Check related investigations" })).toBeVisible();
});

it("shows partial coverage warning and never claims 'no matches' on error", async () => {
  const source = detailOf();
  const mock = createIssuesMock();
  const partialRes = matchResultOf(source, {
    candidates: [],
    coverage: {
      status: "partial",
      candidates_examined: 5,
      failed: [{ tracker: "github", message: "GitHub rate limited" }],
      note: "Some candidate details could not be read; showing matches from available data.",
    },
  });
  setIssuesApi({ ...mock, matches: vi.fn(async () => partialRes) });

  const user = userEvent.setup();
  const { rerender } = render(<RelatedIssuesSection issue={source} />);
  await user.click(screen.getByRole("button", { name: "Check related investigations" }));

  expect(await screen.findByText(/Partial check:/)).toBeVisible();
  expect(screen.getByText(/GitHub rate limited/)).toBeVisible();

  expect(screen.queryByText(/No likely related investigations found/)).toBeNull();

  // Error case: must render an alert error, never "No likely related investigations found".
  const updated = detailOf({ updated_at: "2026-12-12T00:00:00Z" });
  setIssuesApi({
    ...mock,
    matches: vi.fn(async () => {
      throw new ApiFailure("forbidden", "GitHub refused access.", 403);
    }),
  });
  rerender(<RelatedIssuesSection issue={updated} />);
  await user.click(screen.getByRole("button", { name: "Check related investigations" }));

  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent(/Couldn’t check related investigations/);
  expect(screen.queryByText(/No likely related investigations found/)).toBeNull();
});

it("hides quietly when matching returns null or 404 issue_matching not found", async () => {
  const source = detailOf();
  const mock = createIssuesMock();
  setIssuesApi({ ...mock, matches: vi.fn(async () => null) });

  const user = userEvent.setup();
  const { container, rerender } = render(<RelatedIssuesSection issue={source} />);
  await user.click(screen.getByRole("button", { name: "Check related investigations" }));
  await waitFor(() => expect(container).toBeEmptyDOMElement());

  const second = detailOf({ updated_at: "2026-12-13T00:00:00Z" });
  setIssuesApi({
    ...mock,
    matches: vi.fn(async () => {
      throw new ApiFailure("not_found", "issue_matching not found", 404);
    }),
  });
  rerender(<RelatedIssuesSection issue={second} />);
  await user.click(screen.getByRole("button", { name: "Check related investigations" }));
  await waitFor(() => expect(container).toBeEmptyDOMElement());
});

it("transitions out of loading to an error alert when source_updated_at mismatches", async () => {
  const source = detailOf({ updated_at: "2026-12-01T00:00:00Z" });
  const mock = createIssuesMock();
  const staleResult = matchResultOf(source, { source_updated_at: "2026-12-02T00:00:00Z" });
  setIssuesApi({ ...mock, matches: vi.fn(async () => staleResult) });

  const user = userEvent.setup();
  render(<RelatedIssuesSection issue={source} />);
  await user.click(screen.getByRole("button", { name: "Check related investigations" }));

  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent(/This issue changed on the tracker; refresh the issue and check again\./);
  expect(screen.getByRole("button", { name: "Check related investigations" })).toBeEnabled();
  expect(screen.queryByRole("button", { name: "Checking…" })).toBeNull();
});

it("withholds unrelated scopes and unavailable thread links", async () => {
  const source = detailOf();
  const result = matchResultOf(source);
  result.candidates[0]!.linked_threads.push("inaccessible");
  setIssuesApi({ ...createIssuesMock(), matches: async () => result });
  const user = userEvent.setup();
  render(<RelatedIssuesSection issue={source} />);
  await user.click(screen.getByRole("button", { name: "Check related investigations" }));
  expect(await screen.findByText("High match")).toBeVisible();
  expect(screen.getAllByRole("link", { name: /Open thread/ })).toHaveLength(1);
  result.candidates[0]!.issue.scope = "other/project";
  await user.click(screen.getByRole("button", { name: "Refresh matches" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("outside this issue’s scope");
  expect(screen.queryByText("High match")).toBeNull();
});

it("prevents refresh during dismissal and hides results on revoked access", async () => {
  const source = detailOf();
  let reject!: (reason: Error) => void;
  const pending = new Promise<void>((_, fail) => { reject = fail; });
  const matchesSpy = vi.fn(async () => matchResultOf(source));
  setIssuesApi({ ...createIssuesMock(), matches: matchesSpy, dismissMatch: () => pending });
  const user = userEvent.setup();
  render(<RelatedIssuesSection issue={source} />);
  await user.click(screen.getByRole("button", { name: "Check related investigations" }));
  await user.click((await screen.findAllByRole("button", { name: "Dismiss" }))[0]!);
  const refresh = screen.getByRole("button", { name: "Refresh matches" });
  expect(refresh).toHaveAttribute("aria-disabled", "true");
  await user.click(refresh);
  expect(matchesSpy).toHaveBeenCalledTimes(1);
  await act(async () => reject(new ApiFailure("forbidden", "Access revoked.", 403)));
  expect(await screen.findByRole("alert")).toHaveTextContent("Access revoked.");
  expect(screen.queryByText("High match")).toBeNull();
});
