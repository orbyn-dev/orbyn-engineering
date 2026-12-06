import { act, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { PullRequestDetail } from "../../../api/types";
import { resetMergeOptions, useMergeOptions } from "../model/mergeOptions";
import { MergeDialog } from "./MergeDialog";

const detail = {
  pull: { number: 142, base: "main", title: "Return to the page people came from" },
  body: "Login returns people to the page they came from.\n\n- Checks that next stays on this origin\n- Tests cover the redirect and the fallback",
  head_sha: "abc",
} as unknown as PullRequestDetail;

const flush = () => act(async () => void (await Promise.resolve()));

beforeEach(() => {
  localStorage.clear();
  resetMergeOptions();
  vi.spyOn(pullsApi, "creditsSetting").mockResolvedValue(false);
  vi.spyOn(pullsApi, "merge").mockResolvedValue(undefined);
});
afterEach(() => vi.restoreAllMocks());

/** The page's dialog: the merge menu already chose the method, so the dialog only says which. */
const open = async (method = "squash") => {
  const view = render(<MergeDialog projectId="p" detail={detail} initialMethod={method} fixedMethod onClose={vi.fn()} onMerged={vi.fn()} onStale={vi.fn()} />);
  await flush();
  return view;
};

const expectStageFields = () => {
  expect(screen.getByRole("dialog", { name: "Merge pull request", hidden: true })).toBeInTheDocument();
  expect(screen.getByText("Squash and merge #142 into main.")).toBeInTheDocument();
  const message = screen.getByRole("textbox", { name: "Commit message" }) as HTMLTextAreaElement;
  expect(message.value).toContain("Login returns people to the page they came from.");
  expect(message.value).toContain("- Checks that next stays on this origin");
  expect(message.value).toContain("- Tests cover the redirect and the fallback");
  expect(screen.getByRole("checkbox", { name: "Merge when checks pass" })).not.toBeChecked();
  expect(screen.getByRole("checkbox", { name: "Delete the branch" })).not.toBeChecked();
  expect(screen.getByRole("button", { name: "Cancel" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Merge" })).toBeEnabled();
};

describe("the merge dialog on the page", () => {
  it("pr-detail-merge-dialog: says which method it merges with, shows the commit message, the options and the credits switch, and offers Cancel and Merge", async () => {
    await open();
    expect(screen.getByRole("dialog", { name: "Merge pull request", hidden: true })).toBeInTheDocument();
    expect(screen.getByText("Squash and merge #142 into main.")).toBeInTheDocument();
    expect(screen.queryByRole("combobox", { name: "Merge method" })).toBeNull();
    const message = screen.getByRole("textbox", { name: "Commit message" }) as HTMLTextAreaElement;
    expect(message.value).toContain("Login returns people to the page they came from.");
    expect(message.value).toContain("- Checks that next stays on this origin");
    expect(message.value).toContain("- Tests cover the redirect and the fallback");
    expect(screen.getByRole("checkbox", { name: "Merge when checks pass" })).not.toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Delete the branch" })).not.toBeChecked();
    expect(screen.getByRole("switch", { name: "Remove agent credits" })).toHaveAccessibleDescription("Follows your account setting. Credit lines stay in this merge.");
    expect(screen.getByRole("button", { name: "Cancel" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Merge" })).toBeEnabled();
    expect(pullsApi.merge).not.toHaveBeenCalled();
  });

  it("pr-detail-merge-dialog-auto: with Merge when checks pass on, the confirm button reads Enable auto-merge and sends auto", async () => {
    const menu = renderHook(() => useMergeOptions("p", 142));
    act(() => menu.result.current.setAuto(true));
    await open();
    expect(menu.result.current.auto).toBe(true);
    expect(screen.getByRole("checkbox", { name: "Merge when checks pass" })).toBeChecked();
    expect(screen.queryByRole("button", { name: "Merge" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Enable auto-merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).toMatchObject({ method: "squash", auto: true });
  });

  it("pr-detail-merge-dialog-rebase: a rebase says so, draws no commit message, and keeps the options and the credits switch", async () => {
    await open("rebase");
    expect(screen.getByText("Rebase and merge #142 into main.")).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Commit message" })).toBeNull();
    expect(screen.getByRole("checkbox", { name: "Merge when checks pass" })).toBeInTheDocument();
    expect(screen.getByRole("checkbox", { name: "Delete the branch" })).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "Remove agent credits" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Merge" })).toBeEnabled();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    // A rebase carries no message.
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).not.toHaveProperty("body");
  });

  it("pr-detail-merge-dialog-busy: while the merge runs, Merge shows it is busy and nothing in the footer can be pressed twice", async () => {
    vi.mocked(pullsApi.merge).mockReturnValue(new Promise(() => {}));
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(screen.getByRole("button", { name: "Merge" })).toHaveAttribute("aria-busy", "true");
    expect(screen.getByRole("button", { name: "Merge" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeDisabled();
    expect(pullsApi.merge).toHaveBeenCalledTimes(1);
  });

  it("pr-detail-merge-dialog-error: a refused merge says why in the dialog, keeps it open and lets Merge be pressed again", async () => {
    const why = "Pull request #142 can’t be merged: the base branch policy requires two approvals.";
    vi.mocked(pullsApi.merge).mockRejectedValue(new ApiFailure("merge_blocked", why, 405));
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(screen.getByRole("alert")).toHaveTextContent(why);
    expect(screen.getByRole("dialog", { name: "Merge pull request", hidden: true })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Merge" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeEnabled();
  });

  it("shipped-merge-credits-chosen-on: switching Remove agent credits on while the account setting is off updates the hint, sends true on merge, and leaves the setting unchanged", async () => {
    vi.mocked(pullsApi.creditsSetting).mockResolvedValue(false);
    const first = await open();
    expectStageFields();
    const credits = screen.getByRole("switch", { name: "Remove agent credits" });
    expect(credits).not.toBeChecked();
    expect(credits).toHaveAccessibleDescription("Follows your account setting. Credit lines stay in this merge.");
    fireEvent.click(credits);
    expect(credits).toBeChecked();
    expect(credits).toHaveAccessibleDescription("Credit lines are stripped from this merge.");
    expect(screen.queryByText(/Follows your account setting\./)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).toMatchObject({ remove_agent_credits: true });
    first.unmount();
    await open();
    const next = screen.getByRole("switch", { name: "Remove agent credits" });
    expect(next).not.toBeChecked();
    expect(next).toHaveAccessibleDescription("Follows your account setting. Credit lines stay in this merge.");
  });

  it("shipped-merge-credits-chosen-off: switching Remove agent credits off while the account setting is on updates the hint, sends false on merge, and starts from the account setting next time", async () => {
    vi.mocked(pullsApi.creditsSetting).mockResolvedValue(true);
    const first = await open();
    expectStageFields();
    const credits = screen.getByRole("switch", { name: "Remove agent credits" });
    expect(credits).toBeChecked();
    expect(credits).toHaveAccessibleDescription("Follows your account setting. Credit lines are stripped from this merge.");
    fireEvent.click(credits);
    expect(credits).not.toBeChecked();
    expect(credits).toHaveAccessibleDescription("Credit lines stay in this merge.");
    expect(screen.queryByText(/Follows your account setting\./)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).toMatchObject({ remove_agent_credits: false });
    first.unmount();
    await open();
    const next = screen.getByRole("switch", { name: "Remove agent credits" });
    expect(next).toBeChecked();
    expect(next).toHaveAccessibleDescription("Follows your account setting. Credit lines are stripped from this merge.");
  });

  it("shipped-merge-credits-unknown: when the account setting cannot be read, the switch starts off with only Follows your account setting., untouched Merge omits credits, and moving the switch sends the choice", async () => {
    vi.mocked(pullsApi.creditsSetting).mockRejectedValueOnce(new ApiFailure("bad_gateway", "no", 502));
    const failed = await open();
    expectStageFields();
    const credits = screen.getByRole("switch", { name: "Remove agent credits" });
    expect(credits).not.toBeChecked();
    expect(credits).toHaveAccessibleDescription("Follows your account setting.");
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).not.toHaveProperty("remove_agent_credits");
    failed.unmount();

    vi.mocked(pullsApi.creditsSetting).mockReturnValueOnce(new Promise(() => {}));
    await open();
    expectStageFields();
    const pending = screen.getByRole("switch", { name: "Remove agent credits" });
    expect(pending).not.toBeChecked();
    expect(pending).toHaveAccessibleDescription("Follows your account setting.");
    fireEvent.click(pending);
    expect(pending).toBeChecked();
    expect(pending).toHaveAccessibleDescription("Credit lines are stripped from this merge.");
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[1]?.[2]).toMatchObject({ remove_agent_credits: true });
  });
});
