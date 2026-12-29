import { act, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock, issueFixtures } from "../../../../mock/issues";
import type { Thread } from "../../../api/types";
import { IssueChip } from "./IssueChip";
import { IssueMark } from "../list/IssueMark";
import { setIssuesApi } from "../api";
import { resetIssueLinks, useCachedThreadIssues, useThreadIssues } from "../model/links";
import type { IssueRef } from "../contract";

const thread = { id: "thread-1", project_id: "p1" } as Thread;
const refOf = (key: string): IssueRef => {
  const one = issueFixtures().find((issue) => issue.key === key)!;
  return { tracker: one.tracker, scope: one.scope, key: one.key, display_key: one.display_key, title: one.title, state: one.state, labels: one.labels };
};

beforeEach(() => { resetIssueLinks(); window.location.hash = ""; });
afterEach(() => { setIssuesApi(null); vi.restoreAllMocks(); });

it("draws no chip while nothing is linked", async () => {
  setIssuesApi(createIssuesMock({ links: {} }));
  render(<IssueChip thread={thread} />);
  await act(async () => { await Promise.resolve(); });
  expect(screen.queryByRole("button", { name: /^Issues/ })).toBeNull();
});

it("says the key, and the shape says the state, then lists the issue with its state, tracker and labels", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(<IssueChip thread={thread} />);
  const chip = await screen.findByRole("button", { name: "Issues: #412" });
  expect(chip).toHaveTextContent("#412");
  expect(chip).toHaveAttribute("aria-label", "Issues: #412");
  expect(chip.querySelector("[data-state=open]")).not.toBeNull();
  await user.click(chip);
  const pop = await screen.findByRole("dialog", { name: "Issues" });
  expect(within(pop).getByText("1 linked issue")).toBeVisible();
  const row = within(pop).getByRole("button", { name: "#412 Login sends people back to /home" });
  expect(within(row).getByText("Open")).toBeVisible();
  expect(within(row).getByText("GitHub")).toBeVisible();
  expect(within(row).getByText("bug")).toBeVisible();
  await user.click(row);
  expect(window.location.hash).toBe("#/issues/github/orbyn-dev%2Forbyn-engineering/412");
});

it("reads Issues 3 with several, in the order they were linked, across trackers, closed ones kept", async () => {
  setIssuesApi(createIssuesMock({ links: { "thread-1": [refOf("412"), refOf("ORB-87"), refOf("391")] } }));
  const user = userEvent.setup();
  render(<IssueChip thread={thread} />);
  const chip = await screen.findByRole("button", { name: "Issues 3" });
  expect(chip).toHaveTextContent("Issues 3");
  expect(chip).toHaveAttribute("aria-label", "Issues 3");
  await user.click(chip);
  const pop = await screen.findByRole("dialog", { name: "Issues" });
  expect(within(pop).getByText("3 linked issues")).toBeVisible();
  const names = within(pop).getAllByRole("button", { name: /^(#|ORB)/ }).map((row) => row.getAttribute("aria-label"));
  expect(names).toEqual(["#412 Login sends people back to /home", "ORB-87 Show Issues next to Pull requests", "#391 Settings rows jump when a scope changes"]);
  expect(within(pop).getByText("Closed")).toBeVisible();
  expect(within(pop).getByText("Linear")).toBeVisible();
});

it("unlinks from this thread with one write and leaves the issue alone", async () => {
  const mock = createIssuesMock({ links: { "thread-1": [refOf("ORB-87"), refOf("412")] } });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssueChip thread={thread} />);
  await user.click(await screen.findByRole("button", { name: "Issues 2" }));
  await user.click(await screen.findByRole("button", { name: "Unlink #412" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "Unlink #412" })).toBeNull());
  expect(mock.writes).toEqual(["unlink:thread-1:412"]);
  expect(screen.getByRole("button", { name: /^ORB-87 / })).toHaveFocus();
});

it("links an issue found by number, words or link, and links nothing until Link is pressed", async () => {
  const mock = createIssuesMock({ links: { "thread-1": [refOf("412")] } });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssueChip thread={thread} />);
  await user.click(await screen.findByRole("button", { name: "Issues: #412" }));
  await user.click(await screen.findByRole("button", { name: "Link an issue…" }));
  const input = await screen.findByRole("combobox", { name: "Issue number or link" });
  await user.type(input, "picker");
  const option = await screen.findByRole("option", { name: /#409/ });
  expect(mock.writes).toEqual([]);
  await user.click(option);
  await user.click(screen.getByRole("button", { name: "Link" }));
  await waitFor(() => expect(mock.writes).toEqual(["link:thread-1:409"]));
  expect(await screen.findByRole("button", { name: "Issues 2" })).toHaveTextContent("Issues 2");
  expect(await screen.findByRole("button", { name: /^#412 / })).toHaveFocus();
});

it("says a number the tracker does not have, names the repository and tracker, and links nothing", async () => {
  const mock = createIssuesMock({ links: { "thread-1": [refOf("412")] } });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssueChip thread={thread} />);
  await user.click(await screen.findByRole("button", { name: "Issues: #412" }));
  await user.click(await screen.findByRole("button", { name: "Link an issue…" }));
  await user.type(await screen.findByRole("combobox", { name: "Issue number or link" }), "9999");
  await user.click(screen.getByRole("button", { name: "Link" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("No issue #9999 in orbyn-dev/orbyn-engineering on GitHub.");
  expect(mock.writes).toEqual([]);
});

it("marks a row with the open ring or the closed tick, names the key in the accessible name, and draws nothing for none", async () => {
  setIssuesApi(createIssuesMock({ links: { a: [refOf("412")], b: [refOf("391")], c: [refOf("412"), refOf("ORB-87"), refOf("409")] } }));
  render(<><IssueMark threadId="a" /><IssueMark threadId="b" /><IssueMark threadId="c" /><IssueMark threadId="none" /></>);
  expect(await screen.findByRole("img", { name: "Issue #412, open" })).toBeVisible();
  expect(screen.getByRole("img", { name: "Issue #391, closed" })).toBeVisible();
  const many = screen.getByRole("img", { name: "3 issues: #412, ORB-87, #409" });
  expect(many).toHaveTextContent("3");
  expect(screen.getAllByRole("img")).toHaveLength(3);
});

it.each([false, true])("keeps both issues unlinked when the first refresh arrives last (second fails %s)", async (fails) => {
  const mock = createIssuesMock({ links: { "thread-1": [refOf("412"), refOf("ORB-87")] } });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssueChip thread={thread} />);
  await user.click(await screen.findByRole("button", { name: "Issues 2" }));
  let finish!: () => void;
  const slow = new Promise<void>((resolve) => { finish = resolve; });
  const refresh = vi.spyOn(mock, "links").mockImplementationOnce(async () => {
    await slow;
    return { "thread-1": [refOf("ORB-87")] };
  });

  if (fails) refresh.mockRejectedValueOnce(new Error("Offline"));
  await user.click(await screen.findByRole("button", { name: "Unlink #412" }));
  await waitFor(() => expect(refresh).toHaveBeenCalledOnce());
  await user.click(screen.getByRole("button", { name: "Unlink ORB-87" }));
  await waitFor(() => expect(refresh).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(screen.queryByRole("button", { name: /^Issues/ })).toBeNull());
  await act(async () => { finish(); });
  expect(mock.writes).toEqual(["unlink:thread-1:412", "unlink:thread-1:ORB-87"]);
  expect(screen.queryByRole("button", { name: /^Issues/ })).toBeNull();
});

it("keeps the list closed when another view links an issue after the last unlink", async () => {
  const mock = createIssuesMock({ links: { "thread-1": [refOf("412")] } });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssueChip thread={thread} />);
  const other = renderHook(() => useThreadIssues(thread.id));
  await user.click(await screen.findByRole("button", { name: "Issues: #412" }));
  await user.click(await screen.findByRole("button", { name: "Unlink #412" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: /^Issues/ })).toBeNull());
  await act(async () => {
    await mock.link(thread.id, refOf("409"));
    await other.result.current.reload();
  });
  expect(screen.getByRole("button", { name: "Issues: #409" })).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("dialog", { name: "Issues" })).toBeNull();
});

it("returns focus to the thread menu and retries only the read after a confirmed final unlink", async () => {
  const mock = createIssuesMock({ links: { "thread-1": [refOf("412")] } });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<header><IssueChip thread={thread} /><button data-details-toggle>Thread menu</button></header>);
  const cached = renderHook(() => useCachedThreadIssues(thread.id));
  await user.click(await screen.findByRole("button", { name: "Issues: #412" }));
  const reads = vi.spyOn(mock, "links").mockRejectedValueOnce(new Error("Offline"));
  const unlink = await screen.findByRole("button", { name: "Unlink #412" });
  unlink.focus();
  await user.keyboard("{Enter}");
  await waitFor(() => expect(cached.result.current.failed).toBe(true));
  expect(screen.queryByRole("button", { name: /^Issues/ })).toBeNull();
  await waitFor(() => expect(screen.getByRole("button", { name: "Thread menu" })).toHaveFocus());
  await act(async () => { await cached.result.current.retry(); });
  expect(cached.result.current.failed).toBe(false);
  expect(cached.result.current.items).toEqual([]);
  expect(reads).toHaveBeenCalledTimes(2);
  expect(mock.writes).toEqual(["unlink:thread-1:412"]);
});

it("surfaces search errors in LinkForm instead of claiming the issue does not exist", async () => {
  const { ApiFailure } = await import("../../../api/client");
  const mock = createIssuesMock({ links: { "thread-1": [refOf("412")] } });
  vi.spyOn(mock, "find").mockRejectedValue(new ApiFailure("unavailable", "Tracker search unavailable", 503));
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssueChip thread={thread} />);

  await user.click(await screen.findByRole("button", { name: "Issues: #412" }));
  await user.click(await screen.findByRole("button", { name: "Link an issue…" }));
  await user.type(screen.getByRole("combobox", { name: "Issue number or link" }), "409");

  expect(await screen.findByRole("alert")).toHaveTextContent("Tracker search unavailable");
  await user.click(screen.getByRole("button", { name: "Link" }));
  expect(screen.getByRole("alert")).toHaveTextContent("Tracker search unavailable");
  expect(screen.getByRole("alert")).not.toHaveTextContent(/No issue/i);
});

it("navigates and selects LinkForm options with ArrowDown, ArrowUp, and Enter", async () => {
  const mock = createIssuesMock({ links: { "thread-1": [refOf("412")] } });
  const second = refOf("409");
  const third = refOf(issueFixtures().find((issue) => issue.key !== "412" && issue.key !== "409")!.key);
  vi.spyOn(mock, "find").mockResolvedValue([second, third]);
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssueChip thread={thread} />);

  await user.click(await screen.findByRole("button", { name: "Issues: #412" }));
  await user.click(await screen.findByRole("button", { name: "Link an issue…" }));
  const input = screen.getByRole("combobox", { name: "Issue number or link" });
  await user.type(input, "4");
  await screen.findByRole("listbox", { name: "Matching issues" });

  await user.keyboard("{ArrowDown}");
  expect(input).toHaveAttribute("aria-activedescendant", "iss-link-option-0");
  await user.keyboard("{ArrowDown}");
  expect(input).toHaveAttribute("aria-activedescendant", "iss-link-option-1");
  await user.keyboard("{ArrowUp}");
  expect(input).toHaveAttribute("aria-activedescendant", "iss-link-option-0");
  await user.keyboard("{Enter}");
  expect(input).toHaveValue(`${second.display_key} ${second.title}`);
  await user.click(screen.getByRole("button", { name: "Link" }));
  await waitFor(() => expect(mock.writes).toContain("link:thread-1:409"));
});
