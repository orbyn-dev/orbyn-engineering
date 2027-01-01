import { act, render, renderHook, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it } from "vitest";
import { createReposMock } from "../../../mock/repos";
import { useWorkspace } from "../../product/state/workspace";
import { setReposApi } from "./api";
import { chooseRepo, repoChoiceLabels, RepoChooser, repoLabel, threadPrimaryRepoId, threadWireRepoId, usePickedRepo, useRepoChoice } from "./choice";
import type { ThreadRepo } from "./contract";

const repo = (id: string, name: string, over: Partial<ThreadRepo> = {}): ThreadRepo => ({ repo_id: id, name, branch: "fix/x", added: 0, deleted: 0, trusted: true, ...over });
const two = [repo("p", "app"), repo("planner", "planner")];

beforeEach(() => { useWorkspace.setState({ threads: { t: { id: "t", project_id: "p" } as never } }); });
afterEach(() => { chooseRepo("t", null); setReposApi(null); });

function Harness() {
  const choice = useRepoChoice("t");
  return <><RepoChooser choice={choice} /><output>{choice.repoId ?? "primary"}</output></>;
}

it("defaults to position 0 as the primary (matching orbyn-core) and sends repo_id when picking a project added later", () => {
  const { result } = renderHook(() => usePickedRepo("t", [repo("planner", "planner"), repo("p", "app")]));
  expect(result.current.primary?.repo_id).toBe("planner");
  expect(result.current.selected?.repo_id).toBe("planner");
  expect(result.current.repoId).toBeUndefined();
  act(() => result.current.choose("p"));
  expect(result.current.selected?.repo_id).toBe("p");
  expect(result.current.repoId).toBe("p");
});

it("routes A,B,P (project added last), P absent, P first, and ordinary threads identically to orbyn-core", () => {
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "P" } as never, "t-ab": { id: "t-ab", project_id: "P" } as never, "t-pab": { id: "t-pab", project_id: "P" } as never } });
  const abp = [repo("A", "Repo A"), repo("B", "Repo B"), repo("P", "Repo P")];
  expect(threadPrimaryRepoId(abp)).toBe("A");
  expect(abp.map((r) => threadWireRepoId(abp, r.repo_id))).toEqual([undefined, "B", "P"]);
  const { result: abpHook } = renderHook(() => usePickedRepo("t", abp));
  expect([abpHook.current.selected?.repo_id, abpHook.current.repoId]).toEqual(["A", undefined]);
  for (const [pick, wire] of [["B", "B"], ["P", "P"], ["A", undefined]] as const) {
    act(() => abpHook.current.choose(pick));
    expect([abpHook.current.selected?.repo_id, abpHook.current.repoId]).toEqual([pick, wire]);
  }
  const { result: abHook } = renderHook(() => usePickedRepo("t-ab", abp.slice(0, 2)));
  expect([abHook.current.selected?.repo_id, abHook.current.repoId]).toEqual(["A", undefined]);
  act(() => abHook.current.choose("B"));
  expect(abHook.current.repoId).toBe("B");
  const { result: pabHook } = renderHook(() => usePickedRepo("t-pab", [abp[2]!, abp[0]!, abp[1]!]));
  expect([pabHook.current.selected?.repo_id, pabHook.current.repoId]).toEqual(["P", undefined]);
  act(() => pabHook.current.choose("A"));
  expect(pabHook.current.repoId).toBe("A");
  chooseRepo("t-ab", null);
  chooseRepo("t-pab", null);
});

it("takes the first repository as the primary when the list does not hold the project's", () => {
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "other" } as never } });
  const { result } = renderHook(() => usePickedRepo("t", two));
  expect(result.current.selected?.repo_id).toBe("p");
  expect(result.current.repoId).toBeUndefined();
});

it("a switch changes the selected repository and its repo_id, and picking the primary again drops it", () => {
  const { result } = renderHook(() => usePickedRepo("t", two));
  act(() => result.current.choose("planner"));
  expect(result.current.selected?.repo_id).toBe("planner");
  expect(result.current.repoId).toBe("planner");
  act(() => result.current.choose("p"));
  expect(result.current.repoId).toBeUndefined();
});

it("a thread with no list (404), or in one repository, has no choice and no repo_id", () => {
  for (const list of [null, [], [repo("p", "app")]]) {
    const { result } = renderHook(() => usePickedRepo("t", list));
    expect(result.current).toMatchObject({ multi: false, selected: null, repoId: undefined });
  }
});

it("draws the chooser with the primary selected, switches on a pick and checks the chosen one", async () => {
  const user = userEvent.setup();
  setReposApi(createReposMock({ threads: { t: two } }));
  render(<Harness />);
  const chip = await screen.findByRole("button", { name: "Repository: app" });
  await user.click(chip);
  const appItem = screen.getByRole("menuitemradio", { name: "app" });
  const plannerItem = screen.getByRole("menuitemradio", { name: "planner" });
  expect(appItem).toHaveAttribute("aria-checked", "true");
  expect(appItem.querySelector('[data-selected-check="true"]')).not.toBeNull();
  expect(plannerItem).toHaveAttribute("aria-checked", "false");
  expect(plannerItem.querySelector('[data-selected-check="true"]')).toBeNull();
  await user.click(plannerItem);
  const switchedChip = await screen.findByRole("button", { name: "Repository: planner" });
  expect(switchedChip).toBeVisible();
  expect(screen.getByRole("status")).toHaveTextContent("planner");
  await user.click(switchedChip);
  expect(screen.getByRole("menuitemradio", { name: "planner" })).toHaveAttribute("aria-checked", "true");
  expect(screen.getByRole("menuitemradio", { name: "app" })).toHaveAttribute("aria-checked", "false");
});

it("exposes Not trusted as an accessible description on untrusted repositories and supports arrow navigation", async () => {
  const user = userEvent.setup();
  setReposApi(createReposMock({ threads: { t: [repo("p", "app"), repo("tools", "Tools", { trusted: false })] } }));
  render(<Harness />);
  await user.click(await screen.findByRole("button", { name: "Repository: app" }));

  const appItem = screen.getByRole("menuitemradio", { name: "app" });
  const toolsItem = screen.getByRole("menuitemradio", { name: "Tools" });
  expect(appItem).toHaveAttribute("aria-checked", "true");
  expect(appItem).not.toHaveAttribute("aria-describedby");
  expect(appItem).toHaveAccessibleDescription("");
  expect(toolsItem).toHaveAttribute("aria-checked", "false");
  expect(toolsItem).toHaveAccessibleDescription("Not trusted");
  expect(appItem).toHaveFocus();

  await user.keyboard("{ArrowDown}");
  expect(toolsItem).toHaveFocus();
  await user.keyboard("{ArrowUp}");
  expect(appItem).toHaveFocus();
});

it("shows nothing of the old thread's repositories while the next thread's read is on its way", async () => {
  const mock = createReposMock({ threads: { a: two } });
  const waiting: ((repos: ThreadRepo[] | null) => void)[] = [];
  mock.threadRepos = (threadId) => (threadId === "a" ? Promise.resolve(two) : new Promise((resolve) => waiting.push(resolve)));
  setReposApi(mock);
  const { result, rerender } = renderHook(({ id }: { id: string }) => useRepoChoice(id), { initialProps: { id: "a" } });
  await waitFor(() => expect(result.current.repos).toHaveLength(2));

  rerender({ id: "b" });
  // Nothing of the old thread's list is drawn for the new one, and no chooser: the new thread's answer is still on its way.
  expect(result.current).toMatchObject({ multi: false, selected: null, repoId: undefined, repos: [] });
  await act(async () => { waiting[0]!([repo("r2", "other")]); });
  expect(result.current).toMatchObject({ multi: false, selected: null, repos: [repo("r2", "other")] });
});

it("draws nothing when the repositories answer 404", async () => {
  setReposApi(createReposMock({ threads: {} }));
  render(<Harness />);
  await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("primary"));
  expect(screen.queryByRole("button", { name: /^Repository:/ })).toBeNull();
});

it("draws a service name as one capped line of text", () => {
  expect(repoLabel("a\nb")).toBe("a b");
  expect(repoLabel("x".repeat(200))).toHaveLength(48);
});

it("uses middle ellipsis in repoLabel so shared-prefix names keep distinguishing suffixes", () => {
  const east = "organization-platform-workspace-service-environment-east";
  const west = "organization-platform-workspace-service-environment-west";
  const eastLabel = repoLabel(east);
  const westLabel = repoLabel(west);
  expect(Array.from(eastLabel)).toHaveLength(48);
  expect(Array.from(westLabel)).toHaveLength(48);
  expect(eastLabel).not.toBe(westLabel);
  expect(eastLabel.endsWith("-east")).toBe(true);
  expect(westLabel.endsWith("-west")).toBe(true);
});

it("keeps shared long-prefix repositories distinct before and after pointer and keyboard selection", async () => {
  const user = userEvent.setup();
  const east = "organization-platform-workspace-service-environment-east";
  const west = "organization-platform-workspace-service-environment-west";
  setReposApi(createReposMock({ threads: { t: [repo("p", east), repo("west", west)] } }));
  render(<Harness />);

  const initialChip = await screen.findByRole("button", { name: `Repository: ${east}` });
  expect(initialChip).toHaveAttribute("title", east);
  expect(initialChip.querySelector(".repos-chip-label")?.textContent).toBe(repoLabel(east));

  await user.click(initialChip);
  const items = screen.getAllByRole("menuitemradio");
  expect(items).toHaveLength(2);
  expect(items.map((item) => item.textContent)).toEqual([repoLabel(east), repoLabel(west)]);
  expect(new Set(items.map((item) => item.textContent)).size).toBe(2);

  // Pointer selection switches to -west.
  await user.click(items[1]!);
  const westChip = await screen.findByRole("button", { name: `Repository: ${west}` });
  expect(westChip).toHaveAttribute("title", west);
  expect(westChip.querySelector(".repos-chip-label")?.textContent).toBe(repoLabel(west));
  expect(screen.getByRole("status")).toHaveTextContent("west");

  // Keyboard navigation switches back to -east.
  await user.click(westChip);
  await waitFor(() => expect(screen.getAllByRole("menuitemradio")[0]).toHaveFocus());
  await user.keyboard("{Enter}");
  const eastChipAgain = await screen.findByRole("button", { name: `Repository: ${east}` });
  expect(eastChipAgain.querySelector(".repos-chip-label")?.textContent).toBe(repoLabel(east));
  expect(screen.getByRole("status")).toHaveTextContent("primary");

  // ArrowDown + Enter moves to the second item (-west) again.
  await user.click(eastChipAgain);
  await waitFor(() => expect(screen.getAllByRole("menuitemradio")[0]).toHaveFocus());
  await user.keyboard("{ArrowDown}{Enter}");
  expect(await screen.findByRole("button", { name: `Repository: ${west}` })).toBeVisible();
  expect(screen.getByRole("status")).toHaveTextContent("west");
});

it("disambiguates equal repository names visually and accessibly by branch or repo_id", async () => {
  const user = userEvent.setup();
  const branchDifferent = [repo("p", "app", { branch: "main" }), repo("r2", "app", { branch: "feat/billing" })];
  const branchLabels = repoChoiceLabels(branchDifferent);
  expect(branchLabels.get("p")).toEqual({ display: "app (main)", full: "app (main)" });
  expect(branchLabels.get("r2")).toEqual({ display: "app (feat/billing)", full: "app (feat/billing)" });

  const sameBranch = [
    repo("p", "app", { branch: "fix/x" }),
    repo("a1b2c3d4-0000-0000-0000-111111111111", "app", { branch: "fix/x" }),
    repo("a1b2c3d4-0000-0000-0000-222222222222", "app", { branch: "fix/x" }),
  ];
  const sameBranchLabels = repoChoiceLabels(sameBranch);
  const displays = [...sameBranchLabels.values()].map((label) => label.display);
  const fulls = [...sameBranchLabels.values()].map((label) => label.full);
  expect(new Set(displays).size).toBe(3);
  expect(new Set(fulls).size).toBe(3);
  for (const label of displays) expect(Array.from(label).length).toBeLessThanOrEqual(48);

  setReposApi(createReposMock({ threads: { t: branchDifferent } }));
  render(<Harness />);
  const chip = await screen.findByRole("button", { name: "Repository: app (main)" });
  expect(chip.querySelector(".repos-chip-label")?.textContent).toBe("app (main)");
  await user.click(chip);
  await user.click(screen.getByRole("menuitemradio", { name: "app (feat/billing)" }));
  expect(await screen.findByRole("button", { name: "Repository: app (feat/billing)" })).toBeVisible();
});

it("keeps names with identical prefixes and suffixes differing only in the middle distinct", async () => {
  const user = userEvent.setup();
  const alpha = "organization-platform-workspace-alpha-service-environment-production";
  const beta = "organization-platform-workspace-beta-service-environment-production";
  // Single-item truncation collides on these two strings; list-aware disambiguation must keep them distinct.
  expect(repoLabel(alpha)).toBe(repoLabel(beta));

  const labels = repoChoiceLabels([repo("p", alpha), repo("r2", beta)]);
  const alphaLabel = labels.get("p")!;
  const betaLabel = labels.get("r2")!;
  expect(alphaLabel.full).toBe(alpha);
  expect(betaLabel.full).toBe(beta);
  expect(alphaLabel.display).not.toBe(betaLabel.display);
  expect(alphaLabel.display).toContain("alpha");
  expect(betaLabel.display).toContain("beta");
  expect(Array.from(alphaLabel.display).length).toBeLessThanOrEqual(48);
  expect(Array.from(betaLabel.display).length).toBeLessThanOrEqual(48);

  setReposApi(createReposMock({ threads: { t: [repo("p", alpha), repo("r2", beta)] } }));
  render(<Harness />);
  const chip = await screen.findByRole("button", { name: `Repository: ${alpha}` });
  expect(chip.querySelector(".repos-chip-label")?.textContent).toBe(alphaLabel.display);
  await user.click(chip);
  const items = screen.getAllByRole("menuitemradio");
  expect(items.map((item) => item.textContent)).toEqual([alphaLabel.display, betaLabel.display]);
  await user.click(items[1]!);
  expect(await screen.findByRole("button", { name: `Repository: ${beta}` })).toBeVisible();
});

it("handles long Unicode and multi-codepoint strings without splitting surrogate pairs", () => {
  const emojiEast = `${"🚀".repeat(55)}-east`;
  const emojiWest = `${"🚀".repeat(55)}-west`;
  expect(repoLabel(emojiEast)).not.toBe(repoLabel(emojiWest));
  expect(Array.from(repoLabel(emojiEast)).length).toBe(48);
  expect(() => encodeURIComponent(repoLabel(emojiEast))).not.toThrow();
  expect(() => encodeURIComponent(repoLabel(emojiWest))).not.toThrow();

  const emojiMidA = `${"🔥".repeat(25)}-alpha-${"✨".repeat(25)}`;
  const emojiMidB = `${"🔥".repeat(25)}-beta-${"✨".repeat(25)}`;
  const cjkA = "東京プラットフォーム基盤サービス環境共通設定ワークスペース-第1クラスタ";
  const cjkB = "東京プラットフォーム基盤サービス環境共通設定ワークスペース-第2クラスタ";

  const labels = repoChoiceLabels([
    repo("p", emojiMidA),
    repo("r2", emojiMidB),
    repo("r3", cjkA),
    repo("r4", cjkB),
  ]);
  const all = [...labels.values()];
  expect(new Set(all.map((item) => item.display)).size).toBe(4);
  expect(new Set(all.map((item) => item.full)).size).toBe(4);
  for (const item of all) {
    expect(Array.from(item.display).length).toBeLessThanOrEqual(48);
    expect(() => encodeURIComponent(item.display)).not.toThrow();
    expect(() => encodeURIComponent(item.full)).not.toThrow();
  }
});

it("caps display labels at 48 code points and terminates on colliding fallback suffixes", () => {
  const longA = `${"a".repeat(25)}-${"x".repeat(40)}-tail`;
  const longB = `${"a".repeat(25)}-${"y".repeat(40)}-tail`;
  const labels = repoChoiceLabels([
    repo("-abcd-first-very-long-id-123456", "app", { branch: "fix/x" }),
    repo("-abcd-second-very-long-id-123456", "app", { branch: "fix/x" }),
    repo("r3", `${"a".repeat(21)}…${"b".repeat(21)} (#4)`),
    repo("r4", longA),
    repo("r5", longB),
    repo("r6", `${"a".repeat(21)}…${"b".repeat(21)} (#4-2)`),
  ]);
  const all = [...labels.values()];
  expect(new Set(all.map((item) => item.display)).size).toBe(6);
  expect(new Set(all.map((item) => item.full)).size).toBe(6);
  for (const item of all) expect(Array.from(item.display).length).toBeLessThanOrEqual(48);
});
