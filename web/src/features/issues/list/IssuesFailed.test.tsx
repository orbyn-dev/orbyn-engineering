import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock, trackerFixtures, type IssuesMock } from "../../../../mock/issues";
import { useUi } from "../../../product/state/ui";
import { IssuesPage } from "./IssuesPage";
import { setIssuesApi } from "../api";
import type { IssueList } from "../contract";

beforeEach(() => { window.location.hash = "#/issues"; });
afterEach(() => { setIssuesApi(null); window.location.hash = ""; vi.restoreAllMocks(); });

const rows = () => document.querySelectorAll(".iss-rows > li");
const only = (...connected: string[]) => trackerFixtures().map((row) => (connected.includes(row.tracker) ? row : { ...row, connected: false, scope: null, detail: "No connection yet." }));

/** The mock's own list answer with the tracker failures the service reports, and the counts it cannot give with them. */
function failing(init: Parameters<typeof createIssuesMock>[0], failed: IssueList["failed"]): IssuesMock {
  const mock = createIssuesMock(init);
  const list = mock.list;
  mock.list = async (...args) => {
    const answer = await list(...args);
    return { ...answer, counts: failed.length > 0 ? null : answer.counts, failed };
  };
  return mock;
}

it("draws the failed block, not the empty block, when the one selected tracker failed", async () => {
  setIssuesApi(failing({ trackers: only("github"), issues: [] }, [{ tracker: "github", message: "GitHub did not answer." }]));
  render(<IssuesPage />);
  expect(await screen.findByRole("heading", { name: "GitHub can’t be reached" })).toBeVisible();
  expect(screen.getByText("GitHub did not answer.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Copy details" })).toBeVisible();
  // The counts the service could not give stay dashes, and the empty block and the Updated line are not drawn.
  expect(screen.getByRole("button", { name: "Open –" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Closed –" })).toBeVisible();
  expect(screen.queryByRole("heading", { name: "No open issues" })).toBeNull();
  expect(screen.queryByText(/^Updated /)).toBeNull();
  expect(rows()).toHaveLength(0);
});

it("names the count and lists every tracker's own message when several failed, and copies those lines", async () => {
  const user = userEvent.setup();
  const writeText = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
  setIssuesApi(failing({ trackers: only("github", "linear"), issues: [] }, [
    { tracker: "github", message: "GitHub did not answer." },
    { tracker: "linear", message: "Linear did not answer." },
  ]));
  render(<IssuesPage />);
  const heading = await screen.findByRole("heading", { name: "Can’t reach 2 trackers" });
  expect(heading).toBeVisible();
  const block = heading.closest(".iss-block")!;
  expect(block).toHaveTextContent("GitHub: GitHub did not answer.");
  expect(block).toHaveTextContent("Linear: Linear did not answer.");
  await user.click(screen.getByRole("button", { name: "Copy details" }));
  expect(writeText).toHaveBeenCalledWith("GitHub: GitHub did not answer.\nLinear: Linear did not answer.");
  expect(useUi.getState().toasts.some((toast) => toast.text === "Copied")).toBe(true);
});

it("keeps the rows and puts a strip above them for a tracker that failed while others answered, and Retry reads the list again", async () => {
  const user = userEvent.setup();
  const mock = failing({}, [{ tracker: "forgejo", message: "Forgejo did not answer." }]);
  setIssuesApi(mock);
  render(<IssuesPage />);
  const strip = await screen.findByRole("alert");
  expect(strip).toHaveTextContent("Forgejo can’t be reached: Forgejo did not answer.");
  expect(rows()).toHaveLength(6);
  expect(mock.listed).toHaveLength(1);
  expect(document.querySelector(".iss-strips")!.compareDocumentPosition(document.querySelector(".iss-rows")!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Retry" }));
  await waitFor(() => expect(mock.listed).toHaveLength(2));
  expect(screen.getByRole("alert")).toHaveTextContent("Forgejo can’t be reached: Forgejo did not answer.");
  expect(rows()).toHaveLength(6);
});

it("keeps the failed block and the active filter when every selected tracker failed, and draws no no-match block", async () => {
  const user = userEvent.setup();
  const mock = failing({ trackers: only("github"), issues: [] }, [{ tracker: "github", message: "GitHub did not answer." }]);
  setIssuesApi(mock);
  render(<IssuesPage />);
  await screen.findByRole("heading", { name: "GitHub can’t be reached" });
  await user.type(screen.getByRole("searchbox", { name: "Search issues" }), "zebra{Enter}");
  await waitFor(() => expect(mock.listed).toHaveLength(2));
  expect(screen.getByRole("heading", { name: "GitHub can’t be reached" })).toBeVisible();
  expect(screen.getByRole("searchbox", { name: "Search issues" })).toHaveValue("zebra");
  expect(screen.getByRole("button", { name: "Remove “zebra”" })).toBeVisible();
  expect(screen.queryByText("No issue matches")).toBeNull();
  expect(screen.queryByRole("heading", { name: "No open issues" })).toBeNull();
  expect(document.querySelector(".iss-strips")).toBeNull();
});

it("puts the strip above the no-match block when only some trackers failed and the filter leaves no rows", async () => {
  const user = userEvent.setup();
  setIssuesApi(failing({}, [{ tracker: "forgejo", message: "Forgejo did not answer." }]));
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });
  await user.type(screen.getByRole("searchbox", { name: "Search issues" }), "zebra{Enter}");
  expect(await screen.findByText("No issue matches")).toBeVisible();
  expect(screen.getByRole("alert")).toHaveTextContent("Forgejo can’t be reached: Forgejo did not answer.");
  expect(document.querySelector(".iss-strips")!.compareDocumentPosition(document.querySelector(".iss-nomatch")!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(screen.queryByRole("heading", { name: "Can’t reach 1 trackers" })).toBeNull();
});

it("suppresses No open issues and names checked and unavailable sources when only some trackers failed and the unfiltered list is empty", async () => {
  setIssuesApi(failing({ issues: [] }, [{ tracker: "forgejo", message: "Forgejo did not answer." }]));
  render(<IssuesPage />);
  expect(await screen.findByRole("heading", { name: "Some issue sources couldn’t be checked" })).toBeVisible();
  expect(screen.queryByRole("heading", { name: "No open issues" })).toBeNull();
  expect(screen.getByText("No open issues found in GitHub and Linear. Forgejo couldn’t be reached.")).toBeVisible();
  expect(screen.getByRole("alert")).toHaveTextContent("Forgejo can’t be reached: Forgejo did not answer.");
  expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
  expect(document.querySelector(".iss-strips")!.compareDocumentPosition(document.querySelector(".iss-block")!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

it("suppresses No open issues and leads with project setup when a connected tracker has no scope", async () => {
  const user = userEvent.setup();
  setIssuesApi(createIssuesMock({
    trackers: [
      { tracker: "github", connected: true, scope: "orbyn-dev/orbyn-engineering" },
      { tracker: "linear", connected: true, scope: null },
    ],
    issues: [],
  }));
  render(<IssuesPage />);
  expect(await screen.findByRole("heading", { name: "Add a project to read Linear issues" })).toBeVisible();
  expect(screen.queryByRole("heading", { name: "No open issues" })).toBeNull();
  expect(screen.getByText(/No open issues found in GitHub\./)).toBeVisible();
  expect(screen.getByText("Linear: Add the project to read its issues.")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Add project in Settings" }));
  expect(window.location.hash).toBe("#/settings/source-control?tab=forges");
});
