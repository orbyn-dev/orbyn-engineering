import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { threads } from "../../../../mock/fixtures";
import { pullsApi } from "../../../api/pulls";
import type { PullRequest } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { useThreadPulls } from "../../pulls";
import { SessionSummary } from "./SessionSummary";

afterEach(() => {
  useThreadPulls.getState().forget("t-done");
  vi.restoreAllMocks();
});

it("keeps healthy linked pull requests and retries only the repository that failed", async () => {
  const thread = threads().find((t) => t.id === "t-done")!;
  useWorkspace.setState({ threads: { [thread.id]: thread } });
  vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
  let blocked = true;
  const linked = vi.spyOn(pullsApi, "linked").mockImplementation(async (_id, _signal, repo) => {
    if (repo && blocked) throw new Error("Unavailable");
    return [{ number: 17, state: "closed", title: repo ? "CSV fixture" : "Invoice export" } as PullRequest];
  });
  await useThreadPulls.getState().syncRepos(thread, [{ repo_id: thread.project_id, name: "app" }, { repo_id: "r2", name: "data" }]);
  linked.mockClear();
  const user = userEvent.setup();
  render(<SessionSummary threadId={thread.id} onClose={vi.fn()} />);
  expect(screen.getByRole("alert")).toHaveTextContent("Some linked pull requests are unavailable");
  await user.click(screen.getByText(/Linked work/));
  expect(screen.getByRole("link", { name: /Invoice export/ })).toBeVisible();
  expect(linked).not.toHaveBeenCalled();
  blocked = false;
  await user.click(screen.getByRole("button", { name: "Retry pull requests" }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(screen.getByRole("link", { name: /CSV fixture/ })).toHaveAttribute("href", "#/pulls/p-app/17?repo=r2");
  expect(linked.mock.calls).toEqual([["t-done", undefined, "r2"]]);
});
