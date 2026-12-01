import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { PullCheck, PullRequestDetail } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { Checks, Description, People } from "./PullSummaryCards";

const check = (over: Partial<PullCheck> = {}): PullCheck => ({
  name: "lint",
  state: "pass",
  url: null,
  workflow: null,
  description: null,
  ...over,
});

const flush = () => act(async () => void (await Promise.resolve()));

beforeEach(() => {
  useUi.setState({ toasts: [] });
});
afterEach(() => vi.restoreAllMocks());

describe("the checks card", () => {
  it("lists every check with its state, description and log, and offers an approval only on a run that waits for one", async () => {
    vi.spyOn(pullsApi, "checks").mockResolvedValue([
      check({ name: "lint", state: "pass" }),
      check({ name: "e2e (macOS)", state: "fail", description: "login ignores unsafe next values", url: "https://example.com/log" }),
      check({ name: "docs", state: "pending", description: "Deploy preview", workflow: "CI" }),
      check({
        name: "fork workflow",
        state: "pending",
        description: "This workflow is awaiting approval from a maintainer",
        url: "https://github.com/o/r/actions/runs/9911",
      }),
      check({ name: "awaiting URL", state: "pending", description: "awaiting approval" }),
    ]);
    render(<Checks projectId="p" number={7} />);
    expect(await screen.findByText("e2e (macOS)")).toBeInTheDocument();
    expect(screen.getByRole("img", { name: "Passing" })).toBeInTheDocument();
    expect(screen.getByRole("img", { name: "Failing" })).toBeInTheDocument();
    // Three checks are pending: two show the pending mark, the third says it too.
    expect(screen.getAllByRole("img", { name: "Pending" })).toHaveLength(3);
    expect(screen.getByText("login ignores unsafe next values")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Open e2e (macOS)" })).toHaveAttribute("href", "https://example.com/log");
    const approvals = screen.getAllByRole("button", { name: "Approve workflow" });
    expect(approvals).toHaveLength(1);
    expect(pullsApi.checks).toHaveBeenCalledWith("p", 7, expect.anything());
  });

  it("draws nothing while the checks load or when the pull request has none", async () => {
    let finish: (checks: PullCheck[]) => void = () => undefined;
    vi.spyOn(pullsApi, "checks").mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    render(<Checks projectId="p" number={7} />);
    await flush();
    expect(screen.queryByText("Checks")).toBeNull();
    await act(async () => finish([]));
    expect(screen.queryByText("Checks")).toBeNull();
  });

  it("approves a waiting run, says so and reads the checks again", async () => {
    const checks = vi.spyOn(pullsApi, "checks").mockResolvedValue([
      check({
        name: "Deploy",
        state: "pending",
        description: "Waiting for approval",
        url: "https://github.com/o/r/actions/runs/9911",
      }),
    ]);
    const approve = vi.spyOn(pullsApi, "approveWorkflow").mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} />);
    await user.click(await screen.findByRole("button", { name: "Approve workflow" }));
    expect(approve).toHaveBeenCalledWith("p", 9911);
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Workflow approved"]);
    await waitFor(() => expect(checks).toHaveBeenCalledTimes(2));
  });

  it("says it could not approve the run, and keeps the waiting check on screen", async () => {
    vi.spyOn(pullsApi, "checks").mockResolvedValue([
      check({
        name: "Deploy",
        state: "pending",
        description: "Waiting for approval",
        url: "https://github.com/o/r/actions/runs/404",
      }),
    ]);
    vi.spyOn(pullsApi, "approveWorkflow").mockRejectedValue(new ApiFailure("forbidden", "GitHub said no.", 403));
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} />);
    await user.click(await screen.findByRole("button", { name: "Approve workflow" }));
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Couldn't approve it. GitHub said no."]);
    expect(screen.getByRole("button", { name: "Approve workflow" })).toBeInTheDocument();
  });
});

describe("the people card", () => {
  const people = async (chosen: string[], load: (signal: AbortSignal) => Promise<{ name: string }[]>, save = vi.fn(async () => undefined)) => {
    render(<People title="Reviewers" chosen={chosen} load={load} save={save} refreshTopic="pull-people:p" />);
    await screen.findByText("Reviewers");
    return save;
  };

  it("shows the chosen people, and adds or removes one from the menu", async () => {
    const user = userEvent.setup();
    const save = vi.fn(async () => undefined);
    const load = vi.fn(async () => [{ name: "sam" }, { name: "riley" }]);
    await people(["sam"], load, save);
    expect(screen.getByText("sam")).toBeInTheDocument();
    const opener = screen.getByRole("button", { name: "Change reviewers" });
    await user.click(opener);
    const menu = await screen.findByRole("menu", { name: "Reviewers" });
    const sam = within(menu).getByRole("menuitem", { name: "sam" });
    expect(sam).toHaveAttribute("aria-current", "true");
    await user.click(within(menu).getByRole("menuitem", { name: "riley" }));
    expect(save).toHaveBeenLastCalledWith(["riley"], []);

    await user.click(opener);
    const again = await screen.findByRole("menu", { name: "Reviewers" });
    await user.click(within(again).getByRole("menuitem", { name: "sam" }));
    expect(save).toHaveBeenLastCalledWith([], ["sam"]);
    expect(load).toHaveBeenCalledWith(expect.anything(), expect.anything());
  });

  it("says it could not change the people", async () => {
    const user = userEvent.setup();
    const save = vi.fn(async () => {
      throw new ApiFailure("forbidden", "GitHub refused.", 403);
    });
    await people([], async () => [{ name: "sam" }], save);
    await user.click(screen.getByRole("button", { name: "Change reviewers" }));
    await user.click(await screen.findByRole("menuitem", { name: "sam" }));
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Couldn't change that. GitHub refused."]);
  });

  it("draws a title with no people when nothing is chosen", async () => {
    await people([], async () => []);
    expect(screen.getByText("Reviewers")).toBeInTheDocument();
    expect(document.querySelectorAll(".pill")).toHaveLength(0);
    expect(screen.getByRole("button", { name: "Change reviewers" })).toBeInTheDocument();
  });
});

describe("the description", () => {
  const detail = (body: string) => ({ body } as PullRequestDetail);

  it("shows the description and offers to edit it", () => {
    render(<Description detail={detail("Fixes the redirect.")} projectId="p" onSave={vi.fn(async () => undefined)} />);
    expect(screen.getByText("Fixes the redirect.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Edit description" })).toBeInTheDocument();
  });

  it("says when there is no description", () => {
    render(<Description detail={detail("")} projectId="p" onSave={vi.fn(async () => undefined)} />);
    expect(screen.getByText("No description provided.")).toBeInTheDocument();
  });

  it("saves the edited description and closes the editor", async () => {
    const onSave = vi.fn(async () => undefined);
    const user = userEvent.setup();
    render(<Description detail={detail("Old words.")} projectId="p" onSave={onSave} />);
    await user.click(screen.getByRole("button", { name: "Edit description" }));
    const editor = screen.getByRole("textbox", { name: "Description" });
    expect(editor).toHaveValue("Old words.");
    await user.clear(editor);
    await user.type(editor, "New words.");
    await user.click(screen.getByRole("button", { name: "Save description" }));
    expect(onSave).toHaveBeenCalledWith("New words.");
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull());
    expect(screen.getByText("Old words.")).toBeInTheDocument();
  });

  it("cancels the editor without saving", async () => {
    const onSave = vi.fn(async () => undefined);
    const user = userEvent.setup();
    render(<Description detail={detail("Old words.")} projectId="p" onSave={onSave} />);
    await user.click(screen.getByRole("button", { name: "Edit description" }));
    await user.clear(screen.getByRole("textbox", { name: "Description" }));
    await user.type(screen.getByRole("textbox", { name: "Description" }), "Discarded.");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull();
    expect(onSave).not.toHaveBeenCalled();
    expect(screen.getByText("Old words.")).toBeInTheDocument();
  });
});
