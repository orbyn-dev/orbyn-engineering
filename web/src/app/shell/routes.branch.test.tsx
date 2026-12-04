import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import "../routeScreens.test-support";
import { api } from "../../api/client";
import { pullsApi } from "../../api/pulls";
import type { FileDiff, Thread } from "../../api/types";
import { routeHref, parseRoute } from "../../product/state/route";
import { useWorkspace } from "../../product/state/workspace";
import { RouteView, type PageRoute } from "./routes";

const thread = { id: "t1", project_id: "p", title: "Return to the page people came from", worktree: { path: "/w", branch: "fix/login", base: "main" } } as Thread;

beforeEach(() => {
  useWorkspace.setState({ threads: { t1: thread }, projects: { data: [{ id: "p", name: "orbyn-engineering" }], error: null, loading: false } } as never);
  vi.spyOn(api, "diff").mockResolvedValue([{ path: "a.ts", status: "M", additions: 3, deletions: 1, patch: "" }] as FileDiff[]);
  vi.spyOn(pullsApi, "list").mockRejectedValue(new Error("the list must not be read for a branch address"));
});
afterEach(() => {
  window.history.replaceState(null, "", "#/");
  cleanup();
  vi.restoreAllMocks();
  useWorkspace.setState({ threads: {} } as never);
});

it("pr-detail-none: the branch address opens the page for a branch with no pull request", async () => {
  vi.spyOn(pullsApi, "branchDetail").mockResolvedValue({ repo_id: "r", branch: "fix/login", remote_ref: null, pull_request: null });
  // The address a person opens, read the way the shell reads it, and drawn by the shell's own route screens.
  window.history.replaceState(null, "", "#/pulls/p/branch/fix%2Flogin");
  const route = parseRoute(window.location.hash) as PageRoute;
  expect(routeHref(route)).toBe("#/pulls/p/branch/fix%2Flogin");
  render(<RouteView route={route} needsProject={false} onScreen={() => undefined} />);
  expect(await screen.findByText("No pull request for fix/login")).toBeInTheDocument();
  expect(await screen.findByRole("textbox", { name: "Title" })).toHaveValue("Return to the page people came from");
  // The git dialog is the one routes.tsx hands in: Open a pull request reaches it.
  fireEvent.click(screen.getByRole("button", { name: "Open a pull request" }));
  expect(await screen.findByRole("dialog")).toBeInTheDocument();
});
