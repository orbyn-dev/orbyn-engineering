import { QueueScope } from "../../../lib/useQueueReturn";
import { useReviewRevision } from "./reviewRevision";
import { PullRepoScope } from "./pullRepo";
import { PullHost } from "./pullHost";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { PullComment, PullRequestDetail, PullThread } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { PullConversation } from "./PullConversation";

const comment = (over: Partial<PullComment> = {}): PullComment => ({
  id: "c1",
  kind: "review",
  author: "sam",
  body: "Does inside() reject //evil.com?",
  created_at: null,
  path: null,
  line: null,
  ...over,
});

const thread = (over: Partial<PullThread> = {}): PullThread => ({
  id: "th1",
  resolved: false,
  path: "auth/login.ts",
  line: 15,
  comments: [comment()],
  ...over,
});

const conversation = (comments: PullComment[] = [], threads: PullThread[] = []) => ({ comments, threads });

const show = async (data = conversation()) => {
  vi.mocked(pullsApi.conversation).mockResolvedValue(data);
  const view = render(<PullConversation review={{ head: "abc", reject: () => false }} projectId="p" number={7} />);
  await waitFor(() => expect(pullsApi.conversation).toHaveBeenCalled());
  return view;
};

const threadFor = (text: string) => {
  const node = screen.getAllByText(text).find((one) => one.closest(".pull-thread"));
  const container = node?.closest<HTMLElement>(".pull-thread");
  if (!container) throw new Error(`No thread around ${text}`);
  return container;
};

beforeEach(() => {
  useUi.setState({ toasts: [] });
  vi.spyOn(pullsApi, "conversation").mockResolvedValue(conversation());
  vi.spyOn(pullsApi, "comment").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "editComment").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "react").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "resolve").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "review").mockResolvedValue(undefined);
});
afterEach(() => vi.restoreAllMocks());

describe("the conversation", () => {
  it("pr-detail-conversation: lists comments and threads with their paths, resolution and reply boxes", async () => {
    const user = userEvent.setup();
    await show(
      conversation(
        [
          comment({ id: "top", author: "sam", body: "Top-level note", created_at: new Date().toISOString() }),
          comment({ id: "anon", author: null, body: "Anonymous note" }),
        ],
        [
          thread({ id: "open", path: "auth/login.ts", line: 15, comments: [comment({ id: "in-thread", author: "riley", body: "Thread note" })] }),
          thread({ id: "resolved", path: null, line: null, resolved: true, comments: [] }),
        ],
      ),
    );
    expect(await screen.findByText("Top-level note")).toBeInTheDocument();
    expect(screen.getByRole("article", { name: "Comment by sam" })).toHaveTextContent("Top-level note");
    expect(screen.getByRole("article", { name: "Comment by riley" })).toHaveTextContent("Thread note");
    expect(screen.getByRole("article", { name: "Comment by someone" })).toHaveTextContent("Anonymous note");
    expect(screen.getByText("Unknown")).toBeInTheDocument();
    expect(screen.getByText("Just now")).toBeInTheDocument();
    expect(screen.getByText("auth/login.ts:15")).toBeInTheDocument();
    expect(screen.getByText("Resolved")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Reply on auth/login.ts" })).toBeInTheDocument();
    const emptyThread = threadFor("Conversation");
    await user.click(emptyThread.querySelector<HTMLButtonElement>(".native-disclosure-trigger")!);
    expect(within(emptyThread).getByRole("textbox", { name: "Reply on conversation" })).toBeInTheDocument();
    expect(within(emptyThread).getByRole("button", { name: "Reply on conversation" })).toBeDisabled();
    expect(within(emptyThread).getByRole("button", { name: "Unresolve conversation" })).toBeInTheDocument();
  });

  it("draws an empty conversation with disabled sending until there is something to say", async () => {
    await show();
    expect(screen.getByRole("heading", { name: "Conversation" })).toBeInTheDocument();
    const textbox = screen.getByRole("textbox", { name: "Leave a comment" });
    expect(textbox).toHaveValue("");
    expect(screen.getByRole("button", { name: "Comment" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Request changes" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Approve" })).toBeEnabled();
    expect(screen.queryByRole("article")).toBeNull();
  });

  it("sends a comment, clears the box and reads the conversation again", async () => {
    const read = vi.mocked(pullsApi.conversation);
    const user = userEvent.setup();
    await show();
    const textbox = screen.getByRole("textbox", { name: "Leave a comment" });
    await user.type(textbox, "A note.");
    await user.click(screen.getByRole("button", { name: "Comment" }));
    expect(pullsApi.comment).toHaveBeenCalledWith("p", 7, "A note.");
    await waitFor(() => expect(textbox).toHaveValue(""));
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  });

  it("approves without a body, and requests changes with one", async () => {
    const user = userEvent.setup();
    await show();
    await user.click(screen.getByRole("button", { name: "Approve" }));
    expect(pullsApi.review).toHaveBeenCalledWith("p", 7, "approve", "", [], undefined, "abc");
    await waitFor(() => expect(pullsApi.conversation).toHaveBeenCalledTimes(2));

    await user.type(screen.getByRole("textbox", { name: "Leave a comment" }), "Please rework this.");
    await user.click(screen.getByRole("button", { name: "Request changes" }));
    expect(pullsApi.review).toHaveBeenLastCalledWith("p", 7, "request_changes", "Please rework this.", [], undefined, "abc");
  });

  it("keeps the body and says nothing was sent when the review fails", async () => {
    vi.mocked(pullsApi.review).mockRejectedValue(new ApiFailure("forbidden", "GitHub refused.", 403));
    const user = userEvent.setup();
    await show();
    const textbox = screen.getByRole("textbox", { name: "Leave a comment" });
    await user.type(textbox, "Keep me.");
    await user.click(screen.getByRole("button", { name: "Request changes" }));
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual([
      "Couldn't send that. GitHub refused.",
    ]);
    expect(textbox).toHaveValue("Keep me.");
    expect(pullsApi.conversation).toHaveBeenCalledTimes(1);
  });
});

describe("editing a comment", () => {
  const showMine = async () => {
    await show(conversation([comment({ id: "c9", kind: "issue", author: "sam", body: "Old words." })]));
    await screen.findByText("Old words.");
  };

  it("edits the text, saves it and reads the conversation again", async () => {
    const read = vi.mocked(pullsApi.conversation);
    const user = userEvent.setup();
    await showMine();
    await user.click(screen.getByRole("button", { name: "Edit comment by sam" }));
    const editor = screen.getByRole("textbox", { name: "Edit comment text" });
    expect(editor).toHaveValue("Old words.");
    await user.clear(editor);
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
    await user.type(editor, "New words.");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(pullsApi.editComment).toHaveBeenCalledWith("p", 7, "c9", "issue", "New words.");
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Edit comment text" })).toBeNull());
  });

  it("cancels without saving", async () => {
    const user = userEvent.setup();
    await showMine();
    await user.click(screen.getByRole("button", { name: "Edit comment by sam" }));
    await user.clear(screen.getByRole("textbox", { name: "Edit comment text" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("textbox", { name: "Edit comment text" })).toBeNull();
    expect(pullsApi.editComment).not.toHaveBeenCalled();
  });

  it("says it could not save, and keeps the editor open", async () => {
    vi.mocked(pullsApi.editComment).mockRejectedValue(new ApiFailure("forbidden", "GitHub refused.", 403));
    const user = userEvent.setup();
    await showMine();
    await user.click(screen.getByRole("button", { name: "Edit comment by sam" }));
    const editor = screen.getByRole("textbox", { name: "Edit comment text" });
    await user.clear(editor);
    await user.type(editor, "Draft.");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual([
      "Couldn't save that. GitHub refused.",
    ]);
    expect(screen.getByRole("textbox", { name: "Edit comment text" })).toHaveValue("Draft.");
  });
});

describe("reacting to a comment", () => {
  const showMine = async () => {
    await show(conversation([comment({ id: "c3", kind: "review", body: "Reaction target." })]));
    await screen.findByText("Reaction target.");
  };

  it("adds a reaction from the menu and says so", async () => {
    const user = userEvent.setup();
    await showMine();
    await user.click(screen.getByRole("button", { name: "React to comment by sam" }));
    const menu = screen.getByRole("menu", { name: "Reactions" });
    expect(within(menu).getAllByRole("menuitem")).toHaveLength(8);
    await user.click(within(menu).getByRole("menuitem", { name: "👍 +1" }));
    expect(pullsApi.react).toHaveBeenCalledWith("p", 7, "c3", "review", "+1");
    await waitFor(() =>
      expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Reaction added"]),
    );
  });

  it("says it could not react", async () => {
    vi.mocked(pullsApi.react).mockRejectedValue(new ApiFailure("forbidden", "GitHub refused.", 403));
    const user = userEvent.setup();
    await showMine();
    await user.click(screen.getByRole("button", { name: "React to comment by sam" }));
    await user.click(screen.getByRole("menuitem", { name: "🚀 rocket" }));
    await waitFor(() =>
      expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual([
        "Couldn't react. GitHub refused.",
      ]),
    );
  });
});

describe("a review thread", () => {
  it("replies to the first comment, clears the reply and reads the conversation again", async () => {
    const read = vi.mocked(pullsApi.conversation);
    const user = userEvent.setup();
    await show(conversation([], [thread({ id: "t1", comments: [comment({ id: "first" })] })]));
    const reply = await screen.findByRole("textbox", { name: "Reply on auth/login.ts" });
    await user.type(reply, "Yes, it does.");
    await user.click(within(threadFor("auth/login.ts:15")).getByRole("button", { name: "Reply on auth/login.ts:15" }));
    expect(pullsApi.comment).toHaveBeenCalledWith("p", 7, "Yes, it does.", "first");
    await waitFor(() => expect(reply).toHaveValue(""));
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  });

  it.each(["New reply", "First reply"])("preserves a new draft (%s) after a head change and delayed reply", async (next) => {
    const user = userEvent.setup();
    let finish!: () => void;
    vi.mocked(pullsApi.comment).mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
    vi.mocked(pullsApi.conversation).mockResolvedValue(conversation([], [thread()]));
    const card = (head: string) => (
      <PullHost.Provider value={{ forge: "github", head_sha: head, pull: { number: 7, url: "https://github.com/a/b/pull/7" } } as PullRequestDetail}>
        <PullConversation projectId="p" number={7} />
      </PullHost.Provider>
    );
    const view = render(card("abc"));
    const reply = await screen.findByRole("textbox", { name: "Reply on auth/login.ts" });
    const send = within(threadFor("auth/login.ts:15")).getByRole("button", { name: "Reply on auth/login.ts:15" });
    await user.type(reply, "First reply");
    await user.click(send);
    view.rerender(card("def"));
    await user.clear(reply);
    await user.type(reply, next);
    expect(send).toBeDisabled();
    await user.click(send);
    await act(async () => { finish(); });
    await waitFor(() => expect(pullsApi.conversation).toHaveBeenCalledTimes(2));
    expect(screen.getByRole("textbox", { name: "Reply on auth/login.ts" })).toHaveValue(next);
    expect(pullsApi.comment).toHaveBeenCalledExactlyOnceWith("p", 7, "First reply", "c1");
    expect(send).toBeEnabled();
  });

  it("keeps the reply and says it could not send it", async () => {
    vi.mocked(pullsApi.comment).mockRejectedValue(new ApiFailure("forbidden", "GitHub refused.", 403));
    const user = userEvent.setup();
    await show(conversation([], [thread()]));
    const reply = await screen.findByRole("textbox", { name: "Reply on auth/login.ts" });
    await user.type(reply, "Keep me.");
    await user.click(within(threadFor("auth/login.ts:15")).getByRole("button", { name: "Reply on auth/login.ts:15" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't reply. GitHub refused.");
    expect(reply).toHaveValue("Keep me.");
    expect(within(threadFor("auth/login.ts:15")).getByRole("button", { name: "Reply on auth/login.ts:15" })).toBeEnabled();
  });

  it("resolves an open thread, unresolves a resolved one, and reads both back", async () => {
    const read = vi.mocked(pullsApi.conversation);
    const user = userEvent.setup();
    await show(
      conversation(
        [],
        [
          thread({ id: "open", path: "auth/login.ts", line: 15 }),
          thread({ id: "done", path: "auth/logout.ts", line: 8, resolved: true }),
        ],
      ),
    );
    const open = threadFor("auth/login.ts:15");
    const done = threadFor("auth/logout.ts:8");
    await user.click(within(open).getByRole("button", { name: "Resolve auth/login.ts:15" }));
    expect(pullsApi.resolve).toHaveBeenCalledWith("p", 7, "open", true);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    await user.click(done.querySelector<HTMLButtonElement>(".native-disclosure-trigger")!);
    await user.click(within(done).getByRole("button", { name: "Unresolve auth/logout.ts:8" }));
    expect(pullsApi.resolve).toHaveBeenCalledWith("p", 7, "done", false);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(3));
  });

  it("says it could not change the resolution", async () => {
    vi.mocked(pullsApi.resolve).mockRejectedValue(new ApiFailure("forbidden", "GitHub refused.", 403));
    const user = userEvent.setup();
    await show(conversation([], [thread()]));
    await user.click(within(threadFor("auth/login.ts:15")).getByRole("button", { name: "Resolve auth/login.ts:15" }));
    await waitFor(() =>
      expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual([
        "Couldn't change that. GitHub refused.",
      ]),
    );
  });

  it("keeps its open state when the person toggles the thread", async () => {
    const user = userEvent.setup();
    await show(conversation([], [thread()]));
    const container = threadFor("auth/login.ts:15");
    const trigger = container.querySelector<HTMLButtonElement>(".native-disclosure-trigger")!;
    expect(container).toHaveAttribute("data-open", "true");
    await user.click(trigger);
    expect(container).toHaveAttribute("data-open", "false");
    await user.click(trigger);
    expect(container).toHaveAttribute("data-open", "true");
  });
});

it("keeps review summaries read-only and links unsupported thread actions to the exact Forgejo instance", async () => {
  const url = "https://code.example.org/mount/ada/repo/pulls/7";
  const host = { forge: "forgejo", head_sha: "abc", capabilities: ["comment", "edit_comment", "react"], pull: { url, number: 7 } } as PullRequestDetail;
  vi.mocked(pullsApi.conversation).mockResolvedValue(conversation([], [thread({ comments: [comment({ id: "review:22" })] })]));
  render(<PullHost.Provider value={host}><PullConversation projectId="p" number={7} /></PullHost.Provider>);
  expect(await screen.findByRole("link", { name: "Open in Forgejo" })).toHaveAttribute("href", url);
  expect(screen.queryByRole("button", { name: /Reply|Resolve|React|Edit comment|Approve/ })).toBeNull();
  expect(screen.getByRole("textbox", { name: "Leave a comment" })).toBeVisible();
});

it.each(["azure", "forgejo"])("posts comments and approval against the displayed %s head", async (forge) => {
  const host = { forge, head_sha: "seen", capabilities: ["comment", "review"] } as PullRequestDetail;
  render(<PullHost.Provider value={host}><PullConversation projectId="p" number={7} /></PullHost.Provider>);
  const user = userEvent.setup();
  await user.type(screen.getByRole("textbox", { name: "Leave a comment" }), "Looks good.");
  await user.click(screen.getByRole("button", { name: "Comment" }));
  expect(pullsApi.comment).toHaveBeenCalledWith("p", 7, "Looks good.", undefined, undefined, "seen");
  await user.click(screen.getByRole("button", { name: "Approve" }));
  expect(pullsApi.review).toHaveBeenCalledWith("p", 7, "approve", "", undefined, undefined, "seen");
});

it.each(["github", "gitlab", "azure", "forgejo"])("pins %s approval to the reviewed commit", async (forge) => {
  const host = { forge, head_sha: "seen", capabilities: ["comment", "review"],
    pull: { number: 7, url: "https://example.org/project/7" } } as PullRequestDetail;
  const view = (head: string | undefined) => (
    <PullHost.Provider value={host}>
      <PullConversation projectId="p" number={7} review={{ head, reject: () => false }} />
    </PullHost.Provider>
  );
  const { rerender } = render(view(undefined));
  const user = userEvent.setup();
  await user.type(screen.getByRole("textbox", { name: "Leave a comment" }), "Please check.");
  for (const head of [undefined, "earlier"]) {
    rerender(view(head));
    expect(screen.getByRole("button", { name: "Approve" })).toBeDisabled();
    if (forge === "gitlab") expect(screen.queryByRole("button", { name: "Request changes" })).toBeNull();
    else expect(screen.getByRole("button", { name: "Request changes" })).toBeDisabled();
    expect(pullsApi.review).not.toHaveBeenCalled();
  }
  rerender(view("seen"));
  await user.click(screen.getByRole("button", { name: "Approve" }));
  expect(pullsApi.review).toHaveBeenCalledWith("p", 7, "approve", "Please check.", [], undefined, "seen");
});

const refreshReview = vi.fn();
function ReplyVisit({ repo, head, visible = true }: { repo: string; head: string; visible?: boolean }) {
  const { review, changed } = useReviewRevision(head, refreshReview, JSON.stringify(["p", repo, 7]));
  const host = { forge: "azure", head_sha: head, capabilities: ["reply"],
    pull: { number: 7, url: "https://dev.azure.com/acme/project/_git/repo/pullrequest/7" } } as PullRequestDetail;
  return <PullRepoScope repoId={repo}><PullHost.Provider value={host}>
    {changed && <span>Review changed</span>}
    {visible && <PullConversation projectId="p" number={7} review={review} />}
  </PullHost.Provider></PullRepoScope>;
}

const visit = (repo: string, head = "abc", visible = true) => (
  <QueueScope><ReplyVisit key={repo} repo={repo} head={head} visible={visible} /></QueueScope>
);
const replyBox = () => screen.findByRole("textbox", { name: "Reply on auth/login.ts" });
const replyButton = () => screen.getByRole("button", { name: "Reply on auth/login.ts:15" });

it.each(["success", "failure"])("owns a pending reply across tab and repository remounts on %s", async (outcome) => {
  const user = userEvent.setup();
  let finish!: () => void;
  vi.mocked(pullsApi.comment).mockImplementationOnce(() => new Promise<void>((resolve, reject) => {
    finish = () => outcome === "success" ? resolve() : reject(new ApiFailure("forbidden", "Refused.", 403));
  }));
  vi.mocked(pullsApi.conversation).mockResolvedValue(conversation([], [thread()]));
  const view = render(visit("a"));
  await user.type(await replyBox(), "For A");
  await user.click(replyButton());
  view.rerender(visit("a", "abc", false));
  expect(screen.queryByRole("textbox")).toBeNull();
  view.rerender(visit("a"));
  expect(await replyBox()).toHaveValue("For A");
  expect(replyButton()).toBeDisabled();
  view.rerender(visit("b"));
  expect(await replyBox()).toHaveValue("");
  await user.type(await replyBox(), "For B");
  view.rerender(visit("a"));
  expect(await replyBox()).toHaveValue("For A");
  expect(replyButton()).toBeDisabled();
  await user.click(replyButton());
  expect(pullsApi.comment).toHaveBeenCalledExactlyOnceWith("p", 7, "For A", "c1", "a", "abc");
  view.rerender(visit("b"));
  await act(async () => { finish(); });
  expect(await replyBox()).toHaveValue("For B");
  expect(screen.queryByRole("alert")).toBeNull();
  expect(useUi.getState().toasts).toEqual([]);
  view.rerender(visit("a"));
  expect(await replyBox()).toHaveValue(outcome === "success" ? "" : "For A");
  if (outcome === "failure") {
    expect(screen.getByRole("alert")).toHaveTextContent("Couldn't reply. Refused.");
    expect(replyButton()).toBeEnabled();
  }
});

it("requires an explicit choice before sending an Azure draft against a new head", async () => {
  const user = userEvent.setup();
  vi.mocked(pullsApi.conversation).mockResolvedValue(conversation([], [thread()]));
  const view = render(visit("a"));
  await user.type(await replyBox(), "Check this line");
  view.rerender(visit("a", "def"));
  await user.type(await replyBox(), "!");
  expect(await replyBox()).toHaveValue("Check this line!");
  expect(replyButton()).toBeDisabled();
  await user.click(replyButton());
  expect(pullsApi.comment).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Use reply on def" }));
  await user.click(replyButton());
  expect(pullsApi.comment).toHaveBeenCalledExactlyOnceWith("p", 7, "Check this line!", "c1", "a", "def");
});

it("never reuses a reply after the root comment or queue identity changes", async () => {
  const user = userEvent.setup();
  const read = vi.mocked(pullsApi.conversation).mockResolvedValue(conversation([], [thread()]));
  const view = render(visit("a"));
  await user.type(await replyBox(), "Only for c1");
  view.rerender(visit("a", "abc", false));
  read.mockResolvedValue(conversation([], [thread({ comments: [comment({ id: "c2" })] })]));
  view.rerender(visit("a"));
  await waitFor(() => expect(screen.getByRole("textbox", { name: "Reply on auth/login.ts" })).toHaveValue(""));
  view.unmount();
  read.mockResolvedValue(conversation([], [thread()]));
  render(visit("a"));
  expect(await replyBox()).toHaveValue("");
  expect(pullsApi.comment).not.toHaveBeenCalled();
});

it("refreshes a rejected reply and blocks retries against the same commit across remounts", async () => {
  const user = userEvent.setup();
  vi.mocked(pullsApi.conversation).mockResolvedValue(conversation([], [thread()]));
  vi.mocked(pullsApi.comment).mockRejectedValueOnce(new ApiFailure("pull_head_changed", "Changed", 409));
  const view = render(visit("a"));
  await user.type(await replyBox(), "Check");
  await user.click(replyButton());
  await waitFor(() => expect(refreshReview).toHaveBeenCalledTimes(1));
  view.rerender(visit("a", "abc", false));
  view.rerender(visit("a"));
  await user.type(await replyBox(), " again");
  expect(replyButton()).toBeDisabled();
  expect(pullsApi.comment).toHaveBeenCalledTimes(1);
  view.rerender(visit("a", "def"));
  expect(await replyBox()).toHaveValue("Check again");
  expect(replyButton()).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "Use reply on def" }));
  await user.click(replyButton());
  expect(pullsApi.comment).toHaveBeenLastCalledWith("p", 7, "Check again", "c1", "a", "def");
});

it.each(["sent", "rejected"])("refreshes the remounted review when a delayed reply is %s", async (result) => {
  const user = userEvent.setup();
  let finish!: () => void;
  vi.mocked(pullsApi.comment).mockImplementationOnce(() => new Promise<void>((resolve, reject) => {
    finish = () => result === "sent" ? resolve() : reject(new ApiFailure("pull_head_changed", "Changed", 409));
  }));
  const read = vi.mocked(pullsApi.conversation).mockResolvedValue(conversation([], [thread()]));
  const view = render(visit("a"));
  await user.type(await replyBox(), "For A");
  await user.click(replyButton());
  view.rerender(visit("b"));
  expect(await replyBox()).toHaveValue("");
  view.rerender(visit("a"));
  expect(await replyBox()).toHaveValue("For A");
  read.mockResolvedValue(conversation([comment({ id: "new", body: "Published reply" })], [thread()]));
  await act(async () => { finish(); });
  if (result === "sent") expect(await screen.findByText("Published reply")).toBeVisible();
  else {
    expect(screen.getByText("Review changed")).toBeVisible();
    expect(replyButton()).toBeDisabled();
  }
});

it("keeps a replacement draft usable when the previous commit is rejected", async () => {
  const user = userEvent.setup();
  let finish!: () => void;
  vi.mocked(pullsApi.comment).mockImplementationOnce(() => new Promise<void>((_, reject) => {
    finish = () => reject(new ApiFailure("pull_head_changed", "Changed", 409));
  }));
  vi.mocked(pullsApi.conversation).mockResolvedValue(conversation([], [thread()]));
  const view = render(visit("a"));
  await user.type(await replyBox(), "Old");
  await user.click(replyButton());
  view.rerender(visit("b"));
  expect(await replyBox()).toHaveValue("");
  view.rerender(visit("a", "def"));
  await user.clear(await replyBox());
  await user.type(await replyBox(), "New");
  await act(async () => { finish(); });
  expect(screen.queryByText("Review changed")).toBeNull();
  expect(replyButton()).toBeEnabled();
  await user.click(replyButton());
  expect(pullsApi.comment).toHaveBeenLastCalledWith("p", 7, "New", "c1", "a", "def");
});

it("supersedes a pending conversation read when a reply finishes during remount", async () => {
  const user = userEvent.setup();
  let finish!: () => void, stale!: () => void;
  vi.mocked(pullsApi.comment).mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
  const read = vi.mocked(pullsApi.conversation).mockResolvedValue(conversation([], [thread()]));
  const view = render(visit("a"));
  await user.type(await replyBox(), "For A");
  await user.click(replyButton());
  view.rerender(visit("b"));
  expect(await replyBox()).toHaveValue("");
  read.mockImplementationOnce(() => new Promise((resolve) => {
    stale = () => resolve(conversation([], [thread()]));
  })).mockResolvedValue(conversation([comment({ body: "Published while loading" })], [thread()]));
  view.rerender(visit("a"));
  expect(stale).toBeDefined();
  await act(async () => { finish(); });
  await act(async () => { stale(); });
  expect(screen.getByText("Published while loading")).toBeVisible();
});

it("focuses Comment edit on open, cancels on Escape, guards duplicate saves, and restores trigger focus", async () => {
  let finish!: () => void;
  vi.mocked(pullsApi.editComment).mockImplementationOnce(() => new Promise<void>((r) => { finish = r; }));
  vi.mocked(pullsApi.conversation).mockResolvedValue(conversation([comment({ id: "c1", body: "Initial" })], []));
  const parentKey = vi.fn();
  const user = userEvent.setup();
  render(<div onKeyDown={parentKey}><PullConversation projectId="p" number={7} /></div>);

  const edit = await screen.findByRole("button", { name: "Edit comment by sam" });
  await user.click(edit);
  expect(screen.getByRole("textbox", { name: "Edit comment text" })).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(edit).toHaveFocus();
  expect(parentKey).not.toHaveBeenCalled();

  await user.click(edit);
  const save = screen.getByRole("button", { name: "Save" });
  await user.click(save);
  await user.click(save);
  expect(pullsApi.editComment).toHaveBeenCalledTimes(1);
  expect(save).toBeDisabled();
  await user.keyboard("{Escape}");
  expect(screen.getByRole("textbox", { name: "Edit comment text" })).toBeInTheDocument();
  await act(async () => { finish(); });
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Edit comment text" })).toBeNull());
  expect(edit).toHaveFocus();
});
