// The service's answer to "which Crew task made this pull request", and the two answers that mean no Run tab: no link, and
// a service that does not have the read. With Crew Preview off it asks nothing, because a Crew route would answer 404 and
// the browser logs that as an error.
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { useConnection } from "../../../product/state/connection";
import * as codeNavigation from "../../../product/state/navigation/codeNavigation";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { isClickableCrewPath, openCrewPathInCode, runLinkClient, setRunLinkClient } from "./link";

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
const preview = (on: boolean) => useConnection.setState({ crewPreview: on });

afterEach(() => {
  setRunLinkClient(null);
  preview(false);
  vi.unstubAllGlobals();
});

describe("the service's run link", () => {
  it("names the task the service answered, asking its project and number", async () => {
    const fetch = vi.fn((_input: RequestInfo | URL, _init?: RequestInit) => Promise.resolve(answer({ task: "task-redirect" })));
    vi.stubGlobal("fetch", fetch);
    preview(true);
    await expect(runLinkClient().forPull("project one", 142)).resolves.toEqual({ task: "task-redirect" });
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(fetch.mock.calls[0]![0]).toBe("/api/crew/flow/run-link?project=project%20one&number=142");
  });

  it("answers no link for a 404, which is also an older service with no such read", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ code: "not_found", message: "no task made it" }, 404))));
    preview(true);
    await expect(runLinkClient().forPull("p1", 142)).resolves.toBeNull();
  });

  it("reports any other failure rather than hiding it", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ code: "internal", message: "the read broke" }, 500))));
    preview(true);
    const failure = await runLinkClient()
      .forPull("p1", 142)
      .catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(ApiFailure);
    expect(failure).toMatchObject({ status: 500 });
  });

  it("asks nothing with Crew Preview off, where every Crew route is absent", async () => {
    const fetch = vi.fn(() => Promise.resolve(answer({ task: "task-redirect" })));
    vi.stubGlobal("fetch", fetch);
    preview(false);
    await expect(runLinkClient().forPull("p1", 142)).resolves.toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("puts the service's own answer back when a test clears its client", async () => {
    const forPull = vi.fn().mockResolvedValue({ task: "task-other" });
    setRunLinkClient({ forPull });
    await expect(runLinkClient().forPull("p1", 142)).resolves.toEqual({ task: "task-other" });
    setRunLinkClient(null);
    preview(false);
    await expect(runLinkClient().forPull("p1", 142)).resolves.toBeNull();
    expect(forPull).toHaveBeenCalledTimes(1);
  });
});

describe("Crew file path Code handoff", () => {
  it("routes file paths, line ranges, and folder globs into Code mode for the worker checkout", () => {
    const openSpy = vi.spyOn(codeNavigation, "openCodeLocation").mockResolvedValue(undefined);
    useWorkspace.setState({ threads: { t1: { id: "t1", project_id: "proj-1", cwd: "/repo" } as never } });

    expect(isClickableCrewPath("src/auth.ts")).toBe(true);
    expect(isClickableCrewPath("src/auth/**")).toBe(true);
    expect(isClickableCrewPath("src/**/*.ts")).toBe(false);

    expect(
      openCrewPathInCode("src/auth.ts#L10-L15", {
        threadId: "t1",
        worktreePath: "/repo/wt-builder",
      }),
    ).toBe(true);
    expect(openSpy).toHaveBeenCalledWith({
      project_id: "proj-1",
      path: "src/auth.ts",
      line: 10,
      endLine: 15,
      column: null,
      switch_to_ide: true,
      worktreePath: "/repo/wt-builder",
    });

    openSpy.mockClear();
    expect(openCrewPathInCode("src/auth/**", { projectId: "proj-1" })).toBe(true);
    expect(openSpy).toHaveBeenCalledWith({
      project_id: "proj-1",
      path: "src/auth",
      line: null,
      column: null,
      switch_to_ide: true,
      directory: true,
    });

    openSpy.mockClear();
    expect(openCrewPathInCode("src/**/*.ts", { projectId: "proj-1" })).toBe(false);
    expect(openSpy).not.toHaveBeenCalled();

    // Reject traversal segments and absolute paths
    for (const unsafe of ["../secret.ts", "src/../secret.ts", "/etc/passwd", "C:\\Windows\\win.ini"]) {
      expect(isClickableCrewPath(unsafe)).toBe(false);
      expect(openCrewPathInCode(unsafe, { projectId: "proj-1" })).toBe(false);
    }
    expect(openSpy).not.toHaveBeenCalled();

    // Bail with a toast when no project can be resolved instead of passing project_id: null
    useWorkspace.setState({ threads: {}, projects: { status: "ready", data: [], error: null } } as never);
    useUi.setState({ toasts: [] });
    expect(openCrewPathInCode("src/auth.ts")).toBe(false);
    expect(openSpy).not.toHaveBeenCalled();
    expect(useUi.getState().toasts.at(-1)?.text).toBe("Open a project first to view this file.");
    vi.restoreAllMocks();
  });
});
