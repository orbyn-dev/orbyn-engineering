import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { PullRequestDetail } from "../../../api/types";
import type { PullWorkItems } from "../../../generated/PullWorkItems";
import { PullHost } from "./pullHost";
import { PullRepoScope } from "./pullRepo";
import { PullWorkItemsCard } from "./PullWorkItemsCard";

const item = { id: 318, title: "Fix rounding on export", state: "In review", url: "https://dev.azure.com/acme/tools/_workitems/edit/318" };
const empty = { scope: "acme/tools/web/42", head_sha: "first", can_edit: true, items: [] };
const linked = { ...empty, items: [item] };
const props = { projectId: "p", number: 42, offline: false, refreshPull: vi.fn() };
const detail = {
  forge: "azure", head_sha: "first",
  pull: { number: 42, url: "https://dev.azure.com/acme/tools/_git/web/pullrequest/42", state: "open" },
} as PullRequestDetail;
const card = (host = detail) => <PullHost.Provider value={host}><PullWorkItemsCard {...props} /></PullHost.Provider>;
const expand = () => screen.getByRole("button", { name: /Azure Boards/ });
const entry = () => screen.getByRole("textbox", { name: "Work item ID" });
const link = () => screen.getByRole("button", { name: "Link" });
afterEach(() => vi.restoreAllMocks());

it("loads on demand, validates IDs and applies the confirmed link and unlink to the selected repository", async () => {
  const user = userEvent.setup();
  const read = vi.spyOn(pullsApi, "workItems").mockResolvedValue(empty);
  const write = vi.spyOn(pullsApi, "setWorkItem").mockResolvedValueOnce(linked).mockResolvedValueOnce(empty);
  render(<PullRepoScope repoId="other">{card()}</PullRepoScope>);
  expect(read).not.toHaveBeenCalled();
  await user.click(expand());
  expect(read).toHaveBeenCalledWith("p", 42, expect.any(AbortSignal), "other");
  expect(screen.getByText("No linked work items.")).toBeVisible();
  for (const id of ["1e3", "0", "2147483648"]) {
    await user.type(entry(), id);
    expect(link()).toBeDisabled();
    await user.clear(entry());
  }
  await user.type(entry(), "318{Enter}");
  expect(write).toHaveBeenCalledWith("p", 42, { id: 318, linked: true, head_sha: "first", scope: empty.scope }, "other");
  expect(screen.getByRole("link", { name: "#318 Fix rounding on export" })).toHaveAttribute("href", item.url);
  expect(screen.getByText(item.state)).toBeVisible();
  expect(entry()).toHaveValue("");
  await user.type(entry(), "318");
  expect(link()).toBeDisabled();
  expect(screen.getByText("Already linked.")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Unlink #318" }));
  expect(write).toHaveBeenLastCalledWith("p", 42, { id: 318, linked: false, head_sha: "first", scope: empty.scope }, "other");
  expect(screen.getByText("No linked work items.")).toBeVisible();
});

it("keeps an uncertain write out of the list until a read resolves it and never retries the write", async () => {
  const user = userEvent.setup();
  const read = vi.spyOn(pullsApi, "workItems").mockResolvedValueOnce(empty).mockResolvedValueOnce(linked);
  let reject!: (error: Error) => void;
  const write = vi.spyOn(pullsApi, "setWorkItem").mockImplementation(() => new Promise((_, fail) => { reject = fail; }));
  render(card());
  await user.click(expand());
  await user.type(entry(), "318{Enter}");
  expect(link()).toBeDisabled();
  expect(expand()).toBeDisabled();
  await act(async () => reject(new Error("timeout")));
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t confirm the change to #318");
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(screen.queryByText("No linked work items.")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Refresh work items" }));
  expect(entry()).toHaveValue("318");
  expect(link()).toBeDisabled();
  expect(read).toHaveBeenCalledTimes(2);
  expect(write).toHaveBeenCalledTimes(1);
});

it.each([{ ...linked, scope: "elsewhere" }, { ...linked, head_sha: "second" }, empty])("rejects a mismatched write receipt", async (result) => {
  const user = userEvent.setup();
  vi.spyOn(pullsApi, "workItems").mockResolvedValue(empty);
  vi.spyOn(pullsApi, "setWorkItem").mockResolvedValue(result);
  render(card());
  await user.click(expand());
  await user.type(entry(), "318{Enter}");
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t confirm");
  expect(screen.queryByRole("link")).toBeNull();
});

it("separates access denial, stale commits and read-only links from an empty list", async () => {
  const user = userEvent.setup();
  vi.spyOn(pullsApi, "workItems")
    .mockRejectedValueOnce(new ApiFailure("forbidden", "denied", 403))
    .mockResolvedValueOnce({
      ...linked,
      can_edit: false,
      items: [
        { ...item, url: "https://example.org/_workitems/edit/318" },
        { ...item, id: 319, url: "https://dev.azure.com/acme/tools/_workitems/edit/319?view=raw" },
        { ...item, id: 320, url: "https://dev.azure.com/acme/tools/_workitems/edit/320#top" },
      ],
    })
    .mockResolvedValueOnce({ ...linked, head_sha: "second" });
  render(card());
  await user.click(expand());
  expect(screen.getByRole("alert")).toHaveTextContent("permissions");
  expect(screen.queryByText("No linked work items.")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Refresh work items" }));
  expect(screen.getByText("#318 Fix rounding on export")).toBeVisible();
  expect(screen.getByText("#319 Fix rounding on export")).toBeVisible();
  expect(screen.getByText("#320 Fix rounding on export")).toBeVisible();
  expect(screen.queryByRole("link")).toBeNull();
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(screen.queryByRole("button", { name: /Unlink/ })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Refresh work items" }));
  expect(screen.queryByText(item.state)).toBeNull();
  await user.click(screen.getByRole("button", { name: "Refresh pull request" }));
  expect(props.refreshPull).toHaveBeenCalledOnce();
});

it("discards a late read after collapsing and reopening the section", async () => {
  const user = userEvent.setup();
  let finish!: (value: PullWorkItems) => void;
  const read = vi.spyOn(pullsApi, "workItems").mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; })).mockResolvedValue(empty);
  render(card());
  await user.click(expand());
  await user.click(expand());
  expect(read.mock.calls[0]?.[2]?.aborted).toBe(true);
  await user.click(expand());
  await act(async () => finish(linked));
  expect(screen.getByText("No linked work items.")).toBeVisible();
  expect(screen.queryByRole("link")).toBeNull();
});

it.each([
  ["git_failed", 409, "sign-in and project access"],
  ["invalid_input", 400, "belong to this Azure project"],
  ["person_required", 403, "Open Orbyn on this computer"],
  ["work_item_unconfirmed", 502, "Couldn’t confirm the change to #318"],
] as const)("explains %s without repeating the change", async (code, status, message) => {
  const user = userEvent.setup();
  vi.spyOn(pullsApi, "workItems").mockResolvedValue(empty);
  const write = vi.spyOn(pullsApi, "setWorkItem").mockRejectedValue(new ApiFailure(code, "provider error", status));
  render(card());
  await user.click(expand());
  await user.type(entry(), "318{Enter}");
  expect(screen.getByRole("alert")).toHaveTextContent(message);
  await user.click(screen.getByRole("button", { name: "Refresh work items" }));
  expect(entry()).toHaveValue("318");
  expect(write).toHaveBeenCalledOnce();
});

it("does not apply a pending change to a newly selected commit", async () => {
  const user = userEvent.setup();
  let finish!: (value: PullWorkItems) => void;
  vi.spyOn(pullsApi, "workItems").mockResolvedValueOnce(empty).mockResolvedValueOnce({ ...empty, head_sha: "second" });
  vi.spyOn(pullsApi, "setWorkItem").mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
  const { rerender } = render(card());
  await user.click(expand());
  await user.type(entry(), "318{Enter}");
  rerender(card({ ...detail, head_sha: "second" }));
  expect(expand()).toHaveAttribute("aria-expanded", "false");
  await user.click(expand());
  await act(async () => finish(linked));
  expect(entry()).toHaveValue("");
  expect(screen.getByText("No linked work items.")).toBeVisible();
});

it("clears a write error and shows a fresh read after collapsing and re-expanding", async () => {
  const user = userEvent.setup();
  const read = vi.spyOn(pullsApi, "workItems").mockResolvedValueOnce(empty).mockResolvedValueOnce(linked);
  const write = vi.spyOn(pullsApi, "setWorkItem").mockRejectedValueOnce(new ApiFailure("work_item_unconfirmed", "provider error", 502));
  render(card());
  await user.click(expand());
  await user.type(entry(), "318{Enter}");
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t confirm the change to #318");
  await user.click(expand());
  await user.click(expand());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByRole("link", { name: "#318 Fix rounding on export" })).toHaveAttribute("href", item.url);
  expect(read).toHaveBeenCalledTimes(2);
  expect(write).toHaveBeenCalledOnce();
});
