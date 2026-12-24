import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { EngineStatus, Project } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { holdFetch, wire } from "../../../wire.test-support";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { DRAFT_KEY, useDraftStore } from "../../../product/state/draftStore";
import { useDraftCheckout } from "../useDraftCheckout";
import { useDraftModelDefaults } from "../useDraftModelDefaults";
import { DraftView } from "./index";

vi.mock("../../../product/shell/shortcuts", async (original) => ({ ...(await original<typeof import("../../../product/shell/shortcuts")>()), useCommand: () => undefined }));
vi.mock("../../workspace/app-chrome/GitHubStarPrompt", () => ({ recordUserPrompt: () => undefined }));
vi.mock("../useDraftCheckout", () => ({ useDraftCheckout: vi.fn() }));
vi.mock("../useDraftModelDefaults", () => ({ useDraftModelDefaults: vi.fn() }));
vi.mock("../../repos", async (original) => ({ ...(await original<typeof import("../../repos")>()), useRepos: () => ({ view: null }) }));

const engine = {
  id: "codex", name: "Codex", installed: true, auth: "logged_in",
  capabilities: { managed: true, permission_modes: ["supervised"], approvals: true, skill_delivery: [] },
} as unknown as EngineStatus;

let mock: MockApi;

const setCheckout = (worktree: string | null) =>
  vi.mocked(useDraftCheckout).mockReturnValue({ worktree, reload: () => undefined, setWorktree: () => undefined, loading: false, error: null });
const setNamingMode = (mode: string) => mock.handle("PUT", "/api/preferences", { values: { branch_naming_mode: mode } });
const reads = () => wire().filter((call) => call.path.startsWith("/api/preferences"));
const line = () => screen.queryByText("Naming the branch…");
const send = () => screen.getByRole("button", { name: "Send" });
const composer = () => screen.getByRole("textbox", { name: "Message" }).closest("form");
const waitForCreateThread = () => waitFor(() =>
  expect(wire().some((call) => call.method === "POST" && call.path === "/api/threads")).toBe(true));

beforeEach(() => {
  mock = installMockFetch();
  setCheckout("seed-one");
  vi.mocked(useDraftModelDefaults).mockReturnValue({
    installed: [engine], engine, model: "m", effort: null, loading: false, error: null,
    explicit: false, overridden: false, choose: () => undefined, reload: () => undefined,
  });
  useWorkspace.setState({
    projects: { data: [{ id: "p-app", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
    engines: { data: [engine], loading: false, error: null },
    threads: {},
    managed: { data: null, loading: false, error: null },
  });
  useUi.setState({ lastModel: { engine: "codex", model: "m", effort: null }, drafts: { [DRAFT_KEY]: "Fix the login timeout" } });
  useDraftStore.setState({ files: [], snapShots: [], reuseWorktree: null, currentCheckout: false });
});

it.each(["semantic", "custom"])("draws the line in %s mode while a new worktree's createThread is pending", async (mode) => {
  setNamingMode(mode);
  const user = userEvent.setup();
  render(<DraftView projectId="p-app" />);
  await waitFor(() => expect(reads()).toHaveLength(1));
  const slow = holdFetch("POST", "/api/threads");
  await user.click(send());
  expect(await screen.findByText("Naming the branch…")).toBeVisible();
  expect(screen.getByRole("status")).toHaveTextContent("Naming the branch…");
  expect(composer()).toHaveAttribute("aria-busy", "true");
  expect(send()).toBeDisabled();
  // The line is enough to hide the suggestions even when the message has already been cleared.
  act(() => useUi.getState().setDraft(DRAFT_KEY, ""));
  expect(document.querySelector(".draft-suggestions")).toBeNull();
  await act(async () => slow.release());
});

it("draws no line in static mode", async () => {
  setNamingMode("static");
  const user = userEvent.setup();
  render(<DraftView projectId="p-app" />);
  await waitFor(() => expect(reads()).toHaveLength(1));
  const slow = holdFetch("POST", "/api/threads");
  await user.click(send());
  await waitForCreateThread();
  expect(line()).toBeNull();
  expect(composer()).not.toHaveAttribute("aria-busy");
  await act(async () => slow.release());
});

it("draws no line for a thread in the current checkout", async () => {
  setCheckout(null);
  setNamingMode("semantic");
  const user = userEvent.setup();
  render(<DraftView projectId="p-app" />);
  await waitFor(() => expect(reads()).toHaveLength(1));
  const slow = holdFetch("POST", "/api/threads");
  await user.click(send());
  await waitForCreateThread();
  expect(line()).toBeNull();
  expect(composer()).not.toHaveAttribute("aria-busy");
  await act(async () => slow.release());
});

it("draws nothing when the naming preference cannot be read", async () => {
  mock.fail("/api/preferences", 1, 503, "unavailable", "Settings unavailable.");
  const user = userEvent.setup();
  render(<DraftView projectId="p-app" />);
  await waitFor(() => expect(reads()).toHaveLength(1));
  const slow = holdFetch("POST", "/api/threads");
  await user.click(send());
  await waitForCreateThread();
  expect(line()).toBeNull();
  expect(composer()).not.toHaveAttribute("aria-busy");
  await act(async () => slow.release());
});

it("drops the line and shows the usual error when creation fails", async () => {
  setNamingMode("semantic");
  mock.fail("/api/threads", 1, 500, "internal", "The worktree could not be created.", "POST");
  const user = userEvent.setup();
  render(<DraftView projectId="p-app" />);
  await waitFor(() => expect(reads()).toHaveLength(1));
  const slow = holdFetch("POST", "/api/threads");
  await user.click(send());
  expect(await screen.findByText("Naming the branch…")).toBeVisible();
  await act(async () => slow.release());
  expect(await screen.findByRole("alert")).toHaveTextContent("The worktree could not be created.");
  expect(line()).toBeNull();
  expect(composer()).not.toHaveAttribute("aria-busy");
  expect(send()).toBeEnabled();
});
