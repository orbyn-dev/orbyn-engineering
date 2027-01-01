import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createReposMock } from "../../../../../mock/repos";
import { api } from "../../../../api/client";
import type { Thread } from "../../../../api/types";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { chooseRepo, RepoList, setReposApi, type ThreadRepo } from "../../../repos";
import { ThreadHeaderMenu } from "../ThreadHeaderMenu";

let currentId = "";
const makeThread = (id: string): Thread => ({ id, project_id: "P", title: "Task", engine: "claude", model: "chosen", cwd: "/work/task", worktree: null, skill_profile: null, active_run: null, last_run_state: null, created_at: "", updated_at: "", scratch: false });
const mkRows = (order: string): ThreadRepo[] => Array.from(order, (id) => ({ repo_id: id, name: `Repo ${id}`, branch: `task/${id}`, added: 0, deleted: 0, trusted: true }));

beforeEach(() => {
  installMockFetch();
  HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) { this.setAttribute("open", ""); };
});
afterEach(() => { cleanup(); if (currentId) chooseRepo(currentId, null); currentId = ""; setReposApi(null); vi.restoreAllMocks(); });

const cases = ["ABP", "AB", "PA"].flatMap((order) => ["default", ...order].map((pick) => ({ order, pick })));

it.each(cases)("UX-833 ThreadHeaderMenu Git… target agrees with displayed repo for $order/$pick", async ({ order, pick }) => {
  const user = userEvent.setup();
  currentId = `menu-${order}-${pick}`;
  const thread = makeThread(currentId);
  const rows = mkRows(order);
  useWorkspace.setState({ threads: { [currentId]: thread as never } });
  setReposApi(createReposMock({ threads: { [currentId]: rows } }));
  const branches = vi.spyOn(api, "branches").mockResolvedValue([{ name: "task/a", current: true, remote: false }] as never);
  const action = vi.spyOn(api, "gitAction").mockResolvedValue({ phases: [{ name: "commit", ok: true, message: null, url: null }] } as never);
  vi.spyOn(api, "settings").mockResolvedValue({ snooze_presets: [] } as never);
  render(<ThreadHeaderMenu thread={thread} phoneActions={{ branch: "main" }} />);
  await user.click(screen.getByRole("button", { name: "Thread menu" }));
  (await within(await screen.findByRole("menu", { name: "Thread menu" })).findByRole("menuitem", { name: "Git…" })).focus();
  await user.keyboard("{ArrowRight}");
  const sub = await screen.findByRole("menu", { name: "Git…" });
  if (pick !== "default") await user.click(within(sub).getByRole("menuitemradio", { name: `Repo ${pick}` }));
  const expected = rows.find((row) => row.repo_id === (pick === "default" ? rows[0]!.repo_id : pick))!;
  await waitFor(() => expect(within(sub).getByRole("menuitemradio", { name: expected.name })).toHaveAttribute("aria-checked", "true"));
  const commit = within(sub).getByRole("menuitem", { name: "Commit" });
  await waitFor(() => expect(commit).toBeEnabled());
  await user.click(commit);
  const dialog = within(await screen.findByRole("dialog"));
  expect(dialog.getByText(`Acts on ${expected.name} only.`)).toBeVisible();
  await user.click(dialog.getByRole("button", { name: "Commit" }));
  await waitFor(() => expect(action).toHaveBeenCalledTimes(1));
  const resolve = (id?: string) => id ?? rows[0]!.repo_id;
  expect(action.mock.calls[0]![1].repo_id).toBe(rows[0]!.repo_id === expected.repo_id ? undefined : expected.repo_id);
  expect(resolve(branches.mock.calls.at(-1)?.[2])).toBe(expected.repo_id);
});

it("UX-833 omits repo_id for ordinary thread in ThreadHeaderMenu and protects position 0 in RepoList for A,B,P", async () => {
  const user = userEvent.setup();
  currentId = "menu-ord";
  const thread = makeThread(currentId);
  useWorkspace.setState({ threads: { [currentId]: thread as never } });
  const mock = createReposMock({ threads: {} });
  setReposApi(mock);
  const branches = vi.spyOn(api, "branches").mockResolvedValue([{ name: "main", current: true, remote: false }] as never);
  const action = vi.spyOn(api, "gitAction").mockResolvedValue({ phases: [{ name: "commit", ok: true, message: null, url: null }] } as never);
  vi.spyOn(api, "settings").mockResolvedValue({ snooze_presets: [] } as never);
  const view = render(<ThreadHeaderMenu thread={thread} phoneActions={{ branch: "main" }} />);
  await user.click(screen.getByRole("button", { name: "Thread menu" }));
  (await within(await screen.findByRole("menu", { name: "Thread menu" })).findByRole("menuitem", { name: "Git…" })).focus();
  await user.keyboard("{ArrowRight}");
  const commit = within(await screen.findByRole("menu", { name: "Git…" })).getByRole("menuitem", { name: "Commit" });
  await waitFor(() => expect(commit).toBeEnabled());
  await user.click(commit);
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Commit" }));
  await waitFor(() => expect(action).toHaveBeenCalledExactlyOnceWith(currentId, { commit_message: "", push: false }));
  expect(branches.mock.calls.every((call) => call.length === 2)).toBe(true);
  view.rerender(<RepoList thread={thread} repos={mkRows("ABP")} reload={() => {}} />);
  expect(screen.queryByRole("button", { name: "Remove Repo A from this thread" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Remove Repo P from this thread" }));
  await user.click(await screen.findByRole("button", { name: "Remove" }));
  await waitFor(() => expect(mock.writes).toEqual(["thread-remove:menu-ord:P"]));
});
