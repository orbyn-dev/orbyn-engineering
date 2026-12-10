import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import "../routeScreens.test-support";
import { pullsApi } from "../../api/pulls";
import { routeHref, parseRoute } from "../../product/state/route";
import { useWorkspace } from "../../product/state/workspace";
import { RouteView, type PageRoute } from "./routes";

beforeEach(() => {
  useWorkspace.setState({ threads: {}, projects: { data: [{ id: "p", name: "orbyn-engineering" }], error: null, loading: false } } as never);
  vi.spyOn(pullsApi, "list").mockRejectedValue(new Error("the list must not be read for a branch address"));
});
afterEach(() => {
  window.history.replaceState(null, "", "#/");
  cleanup();
  vi.restoreAllMocks();
  useWorkspace.setState({ threads: {} } as never);
});

it("pr-detail-none: the branch address opens the page for a branch with no pull request", async () => {
  vi.spyOn(pullsApi, "branchDetail").mockResolvedValue({
    repo_id: "r",
    branch: "fix/login",
    remote_ref: null,
    pull_request: null,
    title: "Return to the page people came from",
    changes: { base: "origin/main", files: 1, additions: 3, deletions: 1 },
  });
  // The address a person opens, read the way the shell reads it, and drawn by the shell's own route screens.
  window.history.replaceState(null, "", "#/pulls/p/branch/fix%2Flogin");
  const route = parseRoute(window.location.hash) as PageRoute;
  expect(routeHref(route)).toBe("#/pulls/p/branch/fix%2Flogin");
  render(<RouteView route={route} needsProject={false} onScreen={() => undefined} />);
  expect(await screen.findByText("No pull request for fix/login")).toBeInTheDocument();
  expect(await screen.findByRole("textbox", { name: "Title" })).toHaveValue("Return to the page people came from");
  // No thread works on the branch: the counts and the actions still come from the branch.
  expect(screen.getByText("1 file changed, +3 −1, not pushed.")).toBeInTheDocument();
  const act = vi.spyOn(pullsApi, "branchAction").mockResolvedValue({ phases: [{ name: "pull_request", ok: true, message: null, url: "https://example.test/pull/1" }], notice: null });
  fireEvent.click(screen.getByRole("button", { name: "Open a pull request" }));
  await waitFor(() => expect(act).toHaveBeenCalled());
});
