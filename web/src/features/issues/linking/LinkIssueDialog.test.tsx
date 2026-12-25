import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock, issueFixtures } from "../../../../mock/issues";
import type { Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { LinkIssueDialog } from "./LinkIssueDialog";
import { StartThreadDialog } from "./StartThreadDialog";
import { setIssuesApi } from "../api";
import type { IssueListFailure } from "../contract";
import { resetIssueLinks } from "../model/links";

const thread = { id: "thread-1", project_id: "p1" } as Thread;
const SAID = "The tracker did not answer.";

beforeEach(() => { resetIssueLinks(); window.location.hash = ""; });
afterEach(() => {
  setIssuesApi(null);
  useWorkspace.setState({ projects: { data: null, error: null, loading: false } });
  vi.restoreAllMocks();
});

// The mock connects GitHub, Forgejo and Linear.
const open = (findFailed: IssueListFailure[]) => {
  const mock = createIssuesMock({ links: {}, findFailed });
  setIssuesApi(mock);
  render(<LinkIssueDialog thread={thread} onClose={() => undefined} />);
  return mock;
};

it("says each tracker that did not answer above the rows, with the core sentence and a quiet Retry, and keeps the rows", async () => {
  open([{ tracker: "forgejo", message: SAID }]);
  const strip = await screen.findByRole("alert");
  expect(strip).toHaveTextContent(`Forgejo can’t be reached: ${SAID}`);
  expect(within(strip).getByRole("button", { name: "Retry" })).toBeVisible();
  const rows = await screen.findAllByRole("option");
  expect(rows.length).toBeGreaterThan(0);
  expect(strip.compareDocumentPosition(rows[0]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(screen.queryByText("Can’t read your trackers")).toBeNull();
});

it("one line for each failed tracker, and the line sits with No issue matches rather than replacing it", async () => {
  open([{ tracker: "forgejo", message: SAID }, { tracker: "linear", message: "The token was refused." }]);
  await userEvent.setup().type(await screen.findByRole("combobox", { name: "Search issues" }), "zzzz-no-such");
  expect(await screen.findByText("No issue matches.")).toBeVisible();
  const alerts = screen.getAllByRole("alert");
  expect(alerts.map((one) => one.textContent)).toEqual([`Forgejo can’t be reached: ${SAID}Retry`, "Linear can’t be reached: The token was refused.Retry"]);
});

it("keeps the Can’t read your trackers block when every connected tracker failed and nothing came back", async () => {
  open([{ tracker: "github", message: SAID }, { tracker: "forgejo", message: SAID }, { tracker: "linear", message: SAID }]);
  await userEvent.setup().type(await screen.findByRole("combobox", { name: "Search issues" }), "zzzz-no-such");
  expect(await screen.findByText("Can’t read your trackers")).toBeVisible();
  expect(screen.queryByText(/can’t be reached/)).toBeNull();
});

it("shows no strip when every tracker answered", async () => {
  open([]);
  await screen.findAllByRole("option");
  expect(screen.queryByRole("alert")).toBeNull();
});

it("Retry on a strip asks the search again", async () => {
  const mock = open([{ tracker: "forgejo", message: SAID }]);
  const retry = await screen.findByRole("button", { name: "Retry" });
  const search = vi.spyOn(mock, "search");
  await userEvent.setup().click(retry);
  await waitFor(() => expect(search).toHaveBeenCalled());
  expect(search.mock.calls.every(([input]) => input === "")).toBe(true);
});

it("StartThreadDialog selects the first project once projects finish loading after mount", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  useWorkspace.setState({ projects: { data: null, error: null, loading: true } });
  const user = userEvent.setup();
  const detail = await mock.get(issueFixtures()[0]!);
  render(<StartThreadDialog issue={detail} onClose={() => undefined} />);
  const dialog = within(await screen.findByRole("dialog"));
  const start = dialog.getByRole("button", { name: "Start thread" });
  expect(start).toBeDisabled();
  act(() => {
    useWorkspace.setState({
      projects: {
        data: [{ id: "p1", name: "Orbyn", path: "/tmp/orbyn", trusted: true, is_git: true, managed: false, scratch: false, created_at: "" }],
        error: null,
        loading: false,
      },
    });
  });
  await waitFor(() => expect(start).toBeEnabled());
  await user.click(start);
  await waitFor(() => expect(mock.writes).toContain(`start:${detail.key}:p1`));
});
