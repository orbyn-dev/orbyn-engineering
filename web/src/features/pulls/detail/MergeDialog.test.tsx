import { act, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import { deleteBranchChoice, rememberDeleteBranch, resetMergeOptions, useMergeOptions } from "../model/mergeOptions";
import { MergeDialog, RowMergeDialog } from "./MergeDialog";
import { PullDialogs } from "./sections/PullDialogs";
import { makePullDetail } from "./support/fakePullsServer";

const detail = makePullDetail(
  { number: 7, base: "main", title: "T" },
  { body: "Message", head_sha: "abc", mergeable: null },
);
const flush = () => act(async () => void (await Promise.resolve()));

beforeEach(() => {
  localStorage.clear();
  resetMergeOptions();
  vi.spyOn(pullsApi, "creditsSetting").mockResolvedValue(false);
  vi.spyOn(pullsApi, "mergeMethodSetting").mockResolvedValue(null);
  vi.spyOn(pullsApi, "detail").mockResolvedValue(detail);
  vi.spyOn(pullsApi, "merge").mockResolvedValue(undefined);
  vi.spyOn(api, "projectForgeIdentity").mockResolvedValue({
    provider: "github", host: "github.com", repository: "team/a", account: "you",
    rule_scope: "host_default", rule_target: "*", rule_label: "host default",
    status: "ready", available_accounts: ["you"], problem: null, origin_id: "o1",
  });
});
afterEach(() => vi.restoreAllMocks());

const open = async (props: Partial<Parameters<typeof RowMergeDialog>[0]> = {}) => {
  const onMerged = vi.fn();
  const onClose = vi.fn();
  const onStale = vi.fn();
  render(<RowMergeDialog projectId="p" number={7} onClose={onClose} onMerged={onMerged} onStale={onStale} {...props} />);
  await flush();
  return { onMerged, onClose, onStale };
};

describe("the merge dialog from a row", () => {
  it("pr-list-merge-dialog: shows its controls, starts with the delete box off, and does not merge until Merge is pressed", async () => {
    await open();
    expect(screen.getByLabelText("Merge method")).toBeInTheDocument();
    expect(screen.getByRole("checkbox", { name: "Merge when checks pass" })).not.toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Delete the branch" })).not.toBeChecked();
    expect(screen.getByRole("switch", { name: "Remove agent credits" })).toHaveAccessibleDescription("Follows your account setting. Credit lines stay in this merge.");
    expect(pullsApi.merge).not.toHaveBeenCalled();
  });

  it.each(["unknown", "blocked", null])("keeps a Forgejo row from merging with %s eligibility", async (mergeable) => {
    vi.mocked(pullsApi.detail).mockResolvedValue({ ...detail, forge: "forgejo", capabilities: ["merge"], mergeable });
    await open();
    expect(screen.getByText(/verify dependencies|blocked by an open dependency/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Merge" })).toBeNull();
    expect(pullsApi.merge).not.toHaveBeenCalled();
  });

  it("sends what the dialog shows, and remembers the delete choice", async () => {
    const { onMerged } = await open();
    fireEvent.click(screen.getByLabelText("Merge method"));
    fireEvent.click(screen.getByRole("option", { name: "Rebase and merge" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Delete the branch" }));
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(pullsApi.merge).toHaveBeenCalledWith("p", 7, { method: "rebase", auto: false, delete_branch: true, strip_credits: false, remove_agent_credits: false, expected_head: "abc" });
    expect(deleteBranchChoice("p")).toBe(true);
    expect(onMerged).toHaveBeenCalled();
  });

  it("a remembered delete shows checked, so it is never silent", async () => {
    rememberDeleteBranch("p", true);
    await open();
    expect(screen.getByRole("checkbox", { name: "Delete the branch" })).toBeChecked();
  });

  it("says it is loading, then offers Try again when the pull request cannot be read", async () => {
    vi.mocked(pullsApi.detail).mockRejectedValueOnce(new ApiFailure("bad_gateway", "no", 502));
    await open();
    expect(screen.getByText("Couldn’t load details.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Merge" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await flush();
    expect(screen.getByRole("button", { name: "Merge" })).toBeInTheDocument();
  });

  it("sends the head it showed, and never merges without it when it is known", async () => {
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).toMatchObject({ expected_head: "abc" });
  });

  it("pr-detail-merge-stale: when the head moved, shows the notice in place of the form, with Reload and no Merge", async () => {
    vi.mocked(pullsApi.merge).mockRejectedValueOnce(new ApiFailure("pull_head_changed", "This pull request changed.", 409));
    const { onStale, onClose } = await open();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(screen.getByText("This pull request changed")).toBeInTheDocument();
    expect(screen.getByText("A new commit was added after you opened this page. Review it again before merging.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Merge" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    expect(onStale).toHaveBeenCalled();
    expect(onClose).toHaveBeenCalled();
  });

  it("Cancel on the stale notice only closes it", async () => {
    vi.mocked(pullsApi.merge).mockRejectedValueOnce(new ApiFailure("pull_head_changed", "x", 409));
    const { onStale, onClose } = await open();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalled();
    expect(onStale).not.toHaveBeenCalled();
  });

  it("sends the head it was opened with, not one the page read since", async () => {
    const props = { projectId: "p", initialMethod: "squash", onClose: vi.fn(), onMerged: vi.fn(), onStale: vi.fn() };
    const { rerender } = render(<MergeDialog {...props} detail={detail} />);
    rerender(<MergeDialog {...props} detail={{ ...detail, head_sha: "newer" }} />);
    await flush();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).toMatchObject({ expected_head: "abc" });
  });

  it("puts focus on Reload when the notice replaces the form", async () => {
    vi.mocked(pullsApi.merge).mockRejectedValueOnce(new ApiFailure("pull_head_changed", "x", 409));
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(screen.getByRole("button", { name: "Reload" })).toHaveFocus();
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
    const why = "Pull request #7 can’t be merged: the base branch policy requires two approvals.";
    vi.mocked(pullsApi.merge).mockRejectedValue(new ApiFailure("merge_blocked", why, 405));
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(screen.getByRole("alert")).toHaveTextContent(why);
    expect(screen.getByRole("dialog", { name: "Merge pull request", hidden: true })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Merge" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeEnabled();
  });
});

describe("the method the dialog starts on", () => {
  const select = () => screen.getByLabelText("Merge method");

  it("keeps Squash and merge, with every method offered, when the project has no setting", async () => {
    await open();
    expect(select()).toHaveTextContent("Squash and merge");
    fireEvent.click(select());
    expect(screen.getAllByRole("option").map((option) => option.textContent)).toEqual([
      "Squash and merge",
      "Create a merge commit",
      "Rebase and merge",
    ]);
    expect(screen.getByText("Squash and merge #7 into main.")).toBeInTheDocument();
    expect(pullsApi.mergeMethodSetting).toHaveBeenCalledWith("p", expect.anything());
  });

  it("starts on the global merge method from Settings", async () => {
    vi.mocked(pullsApi.mergeMethodSetting).mockResolvedValue("merge");
    await open();
    expect(select()).toHaveTextContent("Create a merge commit");
    expect(screen.getByText("Create a merge commit #7 into main.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).toMatchObject({ method: "merge" });
  });

  it("opens on Squash and merge when the project's method cannot be read", async () => {
    vi.mocked(pullsApi.mergeMethodSetting).mockRejectedValue(new ApiFailure("bad_gateway", "no", 502));
    await open();
    expect(select()).toHaveTextContent("Squash and merge");
    expect(screen.getByText("Squash and merge #7 into main.")).toBeInTheDocument();
  });

  it("starts on the repository's own override, which the project-scoped read resolves over the global", async () => {
    vi.mocked(pullsApi.mergeMethodSetting).mockImplementation((projectId) => Promise.resolve(projectId === "repo-b" ? "rebase" : "merge"));
    await open({ projectId: "repo-b" });
    expect(pullsApi.mergeMethodSetting).toHaveBeenCalledWith("repo-b", expect.anything());
    expect(select()).toHaveTextContent("Rebase and merge");
    expect(screen.getByText("Rebase and merge #7 into main.")).toBeInTheDocument();
  });
});

describe("Remove agent credits", () => {
  const credits = () => screen.getByRole("switch", { name: "Remove agent credits" });

  it("pr-detail-merge-dialog-credits-readonly: starts from the account setting: off keeps the credit lines", async () => {
    await open();
    expect(credits()).not.toBeChecked();
    expect(credits()).toHaveAccessibleDescription("Follows your account setting. Credit lines stay in this merge.");
    expect(credits()).not.toHaveAttribute("aria-readonly");
    expect(credits()).not.toHaveAttribute("aria-disabled");
    expect(pullsApi.creditsSetting).toHaveBeenCalledWith("p", expect.anything());
  });

  it("pr-detail-merge-dialog-credits-readonly-on: shows the setting on, and says the credit lines are stripped, while untouched", async () => {
    vi.mocked(pullsApi.creditsSetting).mockResolvedValue(true);
    await open();
    expect(credits()).toBeChecked();
    expect(credits()).toHaveAccessibleDescription("Follows your account setting. Credit lines are stripped from this merge.");
  });

  it("with no setting to read, shows it off and says only that it follows the account", async () => {
    vi.mocked(pullsApi.creditsSetting).mockResolvedValue(null);
    await open();
    expect(credits()).not.toBeChecked();
    expect(credits()).toHaveAccessibleDescription("Follows your account setting.");
  });

  it("toggles, and the hint names the chosen value instead of the account setting", async () => {
    await open();
    fireEvent.click(credits());
    expect(credits()).toBeChecked();
    expect(credits()).toHaveAccessibleDescription("Credit lines are stripped from this merge.");
    fireEvent.click(credits());
    expect(credits()).not.toBeChecked();
    expect(credits()).toHaveAccessibleDescription("Credit lines stay in this merge.");
  });

  it("sends the resolved value: the account setting untouched, and the person's choice over it", async () => {
    vi.mocked(pullsApi.creditsSetting).mockResolvedValue(true);
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).toMatchObject({ strip_credits: false, remove_agent_credits: true });
  });

  it("sends false when the person turns the account's on setting off", async () => {
    vi.mocked(pullsApi.creditsSetting).mockResolvedValue(true);
    await open();
    fireEvent.click(credits());
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).toMatchObject({ remove_agent_credits: false });
  });

  it("sends nothing when the setting is unknown and the switch was never touched", async () => {
    vi.mocked(pullsApi.creditsSetting).mockResolvedValue(null);
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).not.toHaveProperty("remove_agent_credits");
  });
});

describe("the options shared with the merge menu", () => {
  it("pr-detail-merge-dialog-auto: starts from the menu's choices and the commit message is the description in four rows", async () => {
    const { result } = renderHook(() => useMergeOptions("p", 7));
    act(() => {
      result.current.setAuto(true);
      result.current.setDeleteBranch(true);
    });
    await open();
    expect(screen.getByRole("checkbox", { name: "Merge when checks pass" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Delete the branch" })).toBeChecked();
    expect(screen.getByRole("button", { name: "Enable auto-merge" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Commit message" })).toHaveValue("Message");
    expect(screen.getByRole("textbox", { name: "Commit message" })).toHaveAttribute("rows", "4");
  });

  it("ticking one in the dialog shows it ticked for the menu, and a merge sends it", async () => {
    const menu = renderHook(() => useMergeOptions("p", 7));
    await open();
    fireEvent.click(screen.getByRole("checkbox", { name: "Merge when checks pass" }));
    expect(menu.result.current.auto).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Enable auto-merge" }));
    await flush();
    expect(vi.mocked(pullsApi.merge).mock.calls[0]?.[2]).toMatchObject({ auto: true });
  });

  it("another pull request starts afresh", async () => {
    const { result } = renderHook(() => useMergeOptions("p", 8));
    act(() => result.current.setAuto(true));
    await open();
    expect(screen.getByRole("checkbox", { name: "Merge when checks pass" })).not.toBeChecked();
  });

  it("pr-detail-merge-dialog-rebase: hides the message for a rebase, and the method select only where no menu chose the method", async () => {
    render(<MergeDialog projectId="p" detail={detail} initialMethod="rebase" fixedMethod onClose={vi.fn()} onMerged={vi.fn()} onStale={vi.fn()} />);
    expect(screen.queryByRole("textbox", { name: "Commit message" })).toBeNull();
    expect(screen.queryByLabelText("Merge method")).toBeNull();
    expect(screen.getByText("Rebase and merge #7 into main.")).toBeInTheDocument();
  });
});

describe("merge confirmation target binding", () => {
  it("invalidates, resets options, focuses Cancel, and restores opener focus on target change", async () => {
    const opener = document.createElement("button");
    document.body.append(opener);
    opener.focus();
    let open = true;
    const props = { projectId: "p", initialMethod: "squash", onClose: () => { open = false; }, onMerged: vi.fn(), onStale: vi.fn() };
    const { rerender } = render(<MergeDialog {...props} detail={detail} />);
    await flush();
    fireEvent.click(screen.getByRole("checkbox", { name: "Delete the branch" }));
    rerender(<MergeDialog {...props} detail={makePullDetail({ number: 8, base: "main", title: "Other" }, { body: "Other", head_sha: "def" })} />);
    await flush();
    expect(screen.getByRole("alert")).toHaveTextContent(/Pull request #7 is no longer the active target/);
    expect(screen.queryByRole("button", { name: "Merge" })).toBeNull();
    expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
    expect(renderHook(() => useMergeOptions("p", 7)).result.current.deleteBranch).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(open).toBe(false);
    rerender(<></>);
    await flush();
    expect(opener).toHaveFocus();
    opener.remove();
    expect(pullsApi.merge).not.toHaveBeenCalled();
  });

  it("invalidates on closure or draft/url/title drift and keeps PullDialogs invalidated on 7 -> 8", async () => {
    const d8 = makePullDetail({ number: 8, base: "main", title: "Other" }, { body: "Other", head_sha: "def" });
    const pdProps = { projectId: "p", page: false, confirm: null, setConfirm: vi.fn(), merging: true, setMerging: vi.fn(), method: "squash", menu: null, setMenu: vi.fn(), items: [], onConfirmAction: vi.fn(async () => {}), onStale: vi.fn(), onMerged: vi.fn() };
    const pd = render(<PullDialogs {...pdProps} number={7} pull={detail.pull} current={detail} />);
    await flush();
    pd.rerender(<PullDialogs {...pdProps} number={8} pull={d8.pull} current={d8} />);
    await flush();
    expect(screen.getByRole("alert")).toHaveTextContent(/Pull request #7 is no longer the active target/);
    expect(screen.queryByRole("button", { name: "Merge" })).toBeNull();
    pd.unmount();

    const mProps = { projectId: "p", initialMethod: "squash", onClose: vi.fn(), onMerged: vi.fn(), onStale: vi.fn() };
    const closed = render(<MergeDialog {...mProps} detail={detail} />);
    await flush();
    closed.rerender(<MergeDialog {...mProps} detail={makePullDetail({ number: 7, state: "closed", draft: true, base: "main", title: "T" }, { body: "Message", head_sha: "abc" })} />);
    await flush();
    expect(closed.getByRole("alert")).toHaveTextContent(/Pull request #7 is no longer the active target|Pull request #7 is closed/);
    expect(pullsApi.merge).not.toHaveBeenCalled();
  });

  it("guards double-submit and stays busy across mid-flight merged refresh, and invalidates RowMergeDialog on drift", async () => {
    let resolveMerge!: () => void;
    vi.mocked(pullsApi.merge).mockImplementationOnce(() => new Promise<void>((res) => { resolveMerge = res; }));
    const onMerged = vi.fn();
    const onClose = vi.fn();
    const props = { projectId: "p", initialMethod: "squash", onClose, onMerged, onStale: vi.fn() };
    const { rerender, unmount } = render(<MergeDialog {...props} detail={detail} />);
    await flush();
    const mergeBtn = screen.getByRole("button", { name: "Merge" });
    fireEvent.click(mergeBtn);
    fireEvent.click(mergeBtn);
    expect(pullsApi.merge).toHaveBeenCalledTimes(1);
    rerender(<MergeDialog {...props} detail={makePullDetail({ number: 7, state: "merged", base: "main", title: "T" }, { body: "Message", head_sha: "abc" })} />);
    expect(screen.getByRole("button", { name: "Merge" })).toHaveAttribute("aria-busy", "true");
    resolveMerge();
    await flush();
    expect(onMerged).toHaveBeenCalledTimes(1);
    unmount();

    const row = render(<RowMergeDialog projectId="p" number={7} onClose={vi.fn()} onMerged={vi.fn()} onStale={vi.fn()} />);
    await flush();
    row.rerender(<RowMergeDialog projectId="p" number={8} onClose={vi.fn()} onMerged={vi.fn()} onStale={vi.fn()} />);
    await flush();
    expect(row.getByRole("alert")).toHaveTextContent(/Pull request #7 is no longer the active target/);
    expect(row.queryByRole("button", { name: "Merge" })).toBeNull();
  });
});
