import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock, issueFixtures } from "../../../../mock/issues";
import { setViewportWidth } from "../../../test-support";
import { setIssuesApi } from "../api";
import { IssuesPage } from "../list/IssuesPage";

beforeEach(() => { window.location.hash = "#/issues"; setViewportWidth(1440); });
afterEach(() => { setIssuesApi(null); window.location.hash = ""; vi.restoreAllMocks(); });
const details = () => within(screen.getByRole("region", { name: "Issue details" }));
const list = () => within(screen.getByRole("region", { name: "Issues list" }));

it("keeps one live queue and never applies an older response or a previous issue’s actions", async () => {
  const mock = createIssuesMock();
  const original = mock.get;
  let release!: () => void;
  const delayed = new Promise<void>((resolve) => { release = resolve; });
  mock.get = async (ref, signal) => {
    if (ref.key === "409") await delayed;
    return original(ref, signal);
  };
  setIssuesApi(mock);
  render(<IssuesPage />);
  await screen.findByRole("heading", { name: "Login sends people back to /home" });
  const rows = list().getByRole("list", { name: "Issues" });
  const search = list().getByRole("searchbox");
  fireEvent.change(search, { target: { value: "label:unsubmitted" } });
  fireEvent.click(list().getByRole("button", { name: /Project icon picker/ }));
  await waitFor(() => expect(details().getByRole("heading", { name: "Issue #409" })).toBeVisible());
  expect(details().queryByRole("link", { name: "Open on GitHub" })).toBeNull();
  expect(details().queryByRole("button", { name: "Start a thread" })).toBeNull();
  fireEvent.click(list().getByRole("button", { name: /Usage cost filters/ }));
  await details().findByRole("heading", { name: /Usage cost filters/ });
  await act(async () => { release(); await delayed; });
  expect(details().getByRole("link", { name: "Open on GitHub" })).toHaveAttribute("href", expect.stringMatching(/405$/));
  expect(list().getByRole("list", { name: "Issues" })).toBe(rows);
  expect(search).toHaveValue("label:unsubmitted");
  expect(mock.listed).toHaveLength(1);
});

it("never reuses a cached answer for another scope with the same issue number", async () => {
  const first = issueFixtures()[0]!;
  const second = { ...first, scope: "different/repo", title: "Same number, other repository" };
  const mock = createIssuesMock({ issues: [first, second] });
  const get = mock.get;
  let mismatched = true;
  mock.get = async (ref, signal) => get(mismatched && ref.scope === second.scope ? first : ref, signal);
  setIssuesApi(mock);
  render(<IssuesPage />);
  await screen.findByRole("heading", { name: first.title });
  fireEvent.click(list().getByRole("button", { name: second.title }));
  await details().findByRole("alert");
  expect(details().queryByRole("button", { name: "Start a thread" })).toBeNull();
  mismatched = false;
  fireEvent.click(details().getByRole("button", { name: "Retry" }));
  await details().findByRole("heading", { name: second.title });
});

it("keeps the first detail mounted when its implicit selection becomes a deep link", async () => {
  const mock = createIssuesMock();
  const read = vi.spyOn(mock, "get");
  setIssuesApi(mock);
  render(<IssuesPage />);
  const title = "Login sends people back to /home";
  const heading = await screen.findByRole("heading", { name: title });
  fireEvent.click(list().getByRole("button", { name: title }));
  await waitFor(() => expect(window.location.hash).toMatch(/\/412$/));
  expect(details().getByRole("heading", { name: title })).toBe(heading);
  expect(read).toHaveBeenCalledTimes(1);
});
