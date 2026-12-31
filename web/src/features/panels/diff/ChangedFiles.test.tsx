import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { expect, it } from "vitest";
import type { FileDiff } from "../../../api/types";
import { ChangedFiles, fileKey } from "./ChangedFiles";

const file = (path: string, additions = 1): FileDiff => ({ path, status: "modified", additions, deletions: 0, patch: "" });
const repo = (id: string, files?: string[]) => ({ repo_id: id, name: id, branch: "fix/login", added: 4, deleted: 3, trusted: true, files });
const draw = (files: FileDiff[], repos?: ReturnType<typeof repo>[] | null) =>
  render(<ChangedFiles files={files} more={0} selected={null} filter="" onFilter={() => {}} onPick={() => {}} onMore={() => {}} repos={repos} />);

it("is one flat list for a thread with no repositories, as before", () => {
  draw([file("a.ts"), file("b.ts")]);
  expect(screen.queryByRole("heading")).toBeNull();
  expect(screen.getAllByRole("button", { name: /Modified/ })).toHaveLength(2);
});

it("is one flat list when the service does not say which repository a file belongs to", () => {
  draw([file("a.ts")], [repo("engineering"), repo("planner")]);
  expect(screen.queryByRole("heading")).toBeNull();
});

it("groups the files by repository, each group with its branch and counts", () => {
  draw([file("auth/redirect.ts", 2), file("calendar/feed.ts", 3), file("README.md")], [repo("engineering", ["auth/redirect.ts"]), repo("planner", ["calendar/feed.ts"])]);
  const groups = screen.getAllByRole("group").filter((group) => group.classList.contains("fl-repo"));
  expect(groups.map((group) => group.getAttribute("aria-label"))).toEqual(["engineering changes", "planner changes", "Other changed files"]);
  const first = groups[0]!;
  expect(within(first).getByRole("heading", { name: /engineering/ })).toBeVisible();
  expect(within(first).getByText("fix/login")).toBeVisible();
  expect(within(first).getByText("+4 −3")).toBeVisible();
  expect(within(first).getAllByRole("button")).toHaveLength(1);
  expect(within(groups[1]!).getByRole("button", { name: /calendar\/feed.ts/ })).toBeVisible();
});

it("shows hostile repository names and branches as text", () => {
  draw([file("a.ts")], [{ ...repo("<img src=x onerror=alert(1)>", ["a.ts"]), branch: "<b>x</b>" }]);
  expect(screen.getByText("<b>x</b>")).toBeVisible();
  expect(document.querySelector("img")).toBeNull();
  expect(document.querySelector("b")).toBeNull();
});

it("gives each repository's group its own Git menu only when it is told the thread, and never an all-repositories one", () => {
  const files = [file("auth/redirect.ts"), file("calendar/feed.ts")];
  const repos = [repo("engineering", ["auth/redirect.ts"]), repo("planner", ["calendar/feed.ts"])];
  const { unmount } = draw(files, repos);
  expect(screen.queryByRole("button", { name: /Git actions/ })).toBeNull();
  unmount();
  render(<ChangedFiles files={files} more={0} selected={null} filter="" onFilter={() => {}} onPick={() => {}} onMore={() => {}} repos={repos} threadId="t1" />);
  expect(screen.getAllByRole("button", { name: /Git actions for/ }).map((button) => button.getAttribute("aria-label"))).toEqual(["Git actions for engineering", "Git actions for planner"]);
  expect(screen.queryByText(/all repositories/i)).toBeNull();
});

it("groups by the repo_id each file carries and labels a repo-relative path, two repositories each with a README.md", () => {
  render(<ChangedFiles files={[{ ...file("README.md"), repo_id: "engineering" }, { ...file("README.md"), repo_id: "planner" }]} more={0} selected={null} filter="" onFilter={() => {}} onPick={() => {}} onMore={() => {}} repos={[repo("engineering"), repo("planner")]} />);
  const groups = screen.getAllByRole("group").filter((group) => group.classList.contains("fl-repo"));
  expect(groups.map((group) => group.getAttribute("aria-label"))).toEqual(["engineering changes", "planner changes"]);
  for (const group of groups) expect(within(group).getByRole("button", { name: /README\.md/ })).toBeVisible();
});

it("marks only the picked README.md when two repositories each change one, and picks by repository and path", async () => {
  const picked: string[] = [];
  const files = [{ ...file("README.md"), repo_id: "engineering" }, { ...file("README.md"), repo_id: "planner" }];
  render(<ChangedFiles files={files} more={0} selected={fileKey(files[1]!)} filter="" onFilter={() => {}} onPick={(key) => picked.push(key)} onMore={() => {}} repos={[repo("engineering"), repo("planner")]} />);
  const [first, second] = screen.getAllByRole("button", { name: /README\.md/ });
  expect(first).not.toHaveAttribute("aria-current");
  expect(second).toHaveAttribute("aria-current", "true");
  expect(first).toHaveAttribute("tabindex", "-1");
  expect(second).toHaveAttribute("tabindex", "0");
  first!.click();
  expect(picked).toEqual([fileKey(files[0]!)]);
  expect(fileKey(files[0]!)).not.toBe(fileKey(files[1]!));
});

it("keys a file with no repository by its path alone", () => {
  expect(fileKey({ path: "a.ts" })).toBe("a.ts");
});

it("says quietly that a repository's list stopped at the service's cap of 200 files, and not otherwise", () => {
  const many = Array.from({ length: 200 }, (_, at) => `src/f${at}.ts`);
  draw([file("src/f1.ts")], [repo("engineering", many), repo("planner", ["calendar/feed.ts"])]);
  expect(screen.getByText("200 shown")).toBeVisible();
  expect(screen.getAllByText("200 shown")).toHaveLength(1);
  const first = screen.getAllByRole("group").find((group) => group.classList.contains("fl-repo"))!;
  expect(within(first).getByText("200 shown")).toBeVisible();
});

it("says nothing of a cap for 199 files or an untrusted repository", () => {
  const files = Array.from({ length: 199 }, (_, at) => `src/f${at}.ts`);
  draw([file("src/f1.ts")], [repo("engineering", files), { ...repo("planner"), trusted: false, files: null as never }]);
  expect(screen.queryByText("200 shown")).toBeNull();
});

it("SA-PAN-14: focuses the first newly revealed row on Show more without stealing external focus", async () => {
  const all = [file("a.ts"), file("b.ts"), file("c.ts"), file("d.ts")];
  function Harness() {
    const [shown, setShown] = useState(2);
    return (
      <ChangedFiles
        files={all.slice(0, shown)}
        more={all.length - shown}
        selected={null}
        filter=""
        onFilter={() => {}}
        onPick={() => {}}
        onMore={() => setShown(all.length)}
      />
    );
  }
  const user = userEvent.setup();
  const view = render(<Harness />);
  await user.click(screen.getByRole("button", { name: "Show 2 more files" }));
  expect(screen.getByRole("button", { name: /Modified c\.ts/ })).toHaveFocus();
  view.unmount();

  const outside = document.createElement("button");
  outside.textContent = "Outside";
  document.body.append(outside);
  try {
    render(<Harness />);
    outside.focus();
    fireEvent.click(screen.getByRole("button", { name: "Show 2 more files" }));
    expect(outside).toHaveFocus();
  } finally {
    outside.remove();
  }
});

it("UX-735: keeps ArrowDown, ArrowUp, Home, End, and Escape inside an open RepoGitMenu instead of focusing file rows", async () => {
  const user = userEvent.setup();
  const files = [{ ...file("README.md"), repo_id: "Client" }, { ...file("README.md"), repo_id: "Service" }];
  render(<ChangedFiles files={files} more={0} selected={null} filter="" onFilter={() => {}} onPick={() => {}} onMore={() => {}} repos={[repo("Client"), repo("Service")]} threadId="t1" />);

  const clientTrigger = screen.getByRole("button", { name: "Git actions for Client" });
  const fileRows = screen.getAllByRole("button", { name: /README\.md/ });

  await user.click(clientTrigger);
  const menu = await screen.findByRole("menu", { name: "Git menu for Client" });
  const commit = within(menu).getByRole("menuitem", { name: "Commit…" });
  const push = within(menu).getByRole("menuitem", { name: "Push" });
  const createPr = within(menu).getByRole("menuitem", { name: "Create pull request…" });
  expect(commit).toHaveFocus();

  await user.keyboard("{ArrowDown}");
  expect(push).toHaveFocus();
  for (const row of fileRows) expect(row).not.toHaveFocus();

  await user.keyboard("{End}");
  expect(createPr).toHaveFocus();
  for (const row of fileRows) expect(row).not.toHaveFocus();

  await user.keyboard("{ArrowUp}");
  expect(push).toHaveFocus();
  for (const row of fileRows) expect(row).not.toHaveFocus();

  await user.keyboard("{Home}");
  expect(commit).toHaveFocus();
  for (const row of fileRows) expect(row).not.toHaveFocus();

  await user.keyboard("{Escape}");
  expect(screen.queryByRole("menu", { name: "Git menu for Client" })).toBeNull();
  expect(clientTrigger).toHaveFocus();
  for (const row of fileRows) expect(row).not.toHaveFocus();
});

it("UX-735: never moves focus to file rows when an untrusted RepoGitMenu has all items disabled", async () => {
  const user = userEvent.setup();
  const files = [{ ...file("README.md"), repo_id: "Client" }, { ...file("README.md"), repo_id: "Service" }];
  render(<ChangedFiles files={files} more={0} selected={null} filter="" onFilter={() => {}} onPick={() => {}} onMore={() => {}} repos={[{ ...repo("Client"), trusted: false }, repo("Service")]} threadId="t1" />);

  const clientTrigger = screen.getByRole("button", { name: "Git actions for Client" });
  const fileRows = screen.getAllByRole("button", { name: /README\.md/ });

  await user.click(clientTrigger);
  const menu = await screen.findByRole("menu", { name: "Git menu for Client" });
  for (const item of within(menu).getAllByRole("menuitem")) expect(item).toBeDisabled();

  for (const key of ["{ArrowDown}", "{ArrowUp}", "{Home}", "{End}"]) {
    await user.keyboard(key);
    expect(menu).toBeVisible();
    for (const row of fileRows) expect(row).not.toHaveFocus();
  }

  await user.keyboard("{Escape}");
  expect(screen.queryByRole("menu", { name: "Git menu for Client" })).toBeNull();
  expect(clientTrigger).toHaveFocus();
  for (const row of fileRows) expect(row).not.toHaveFocus();
});

it("UX-735: preserves ArrowDown and ArrowUp navigation across file rows in different repositories", async () => {
  const user = userEvent.setup();
  const files = [{ ...file("README.md"), repo_id: "Client" }, { ...file("README.md"), repo_id: "Service" }];
  render(<ChangedFiles files={files} more={0} selected={null} filter="" onFilter={() => {}} onPick={() => {}} onMore={() => {}} repos={[repo("Client"), repo("Service")]} threadId="t1" />);

  const [clientReadme, serviceReadme] = screen.getAllByRole("button", { name: /README\.md/ });
  clientReadme!.focus();
  expect(clientReadme).toHaveFocus();

  await user.keyboard("{ArrowDown}");
  expect(serviceReadme).toHaveFocus();

  await user.keyboard("{ArrowUp}");
  expect(clientReadme).toHaveFocus();
});
