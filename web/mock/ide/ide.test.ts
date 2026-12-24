import { afterEach, describe, expect, it, vi } from "vitest";
import { ideApi } from "../../src/features/ide/api.ts";
import type { IdeStatus } from "../../src/generated/IdeStatus.ts";
import { installMockFetch } from "../../src/test-support.ts";
import { createMockApi } from "../api.ts";
import { createIdeMock, IDE_UNAVAILABLE_REASON } from "./index.ts";

describe("mock /api/ide/* routes", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("returns the default unavailable IdeStatus via createMockApi and ideApi.status()", async () => {
    const api = createMockApi();
    const res = api.handle("GET", "/api/ide/status");
    expect(res.status).toBe(200);
    expect(res.body).toEqual({
      available: false,
      mode: "ade",
      dock: "docked",
      host: null,
      project_id: null,
      worktree_path: null,
      active_file: null,
      reason: IDE_UNAVAILABLE_REASON,
    } satisfies IdeStatus);

    // Staying in ADE mode can toggle dock even without a native IDE host.
    const dockRes = api.handle("POST", "/api/ide/mode", { mode: "ade", dock: "hidden" });
    expect(dockRes.status).toBe(200);
    expect((dockRes.body as IdeStatus).dock).toBe("hidden");

    // Switching to native IDE mode, opening a file, or handing off refuses cleanly when unavailable.
    expect(api.handle("POST", "/api/ide/mode", { mode: "ide", dock: null })).toEqual({
      status: 400,
      body: { code: "invalid_input", message: IDE_UNAVAILABLE_REASON },
    });
    expect(
      api.handle("POST", "/api/ide/open", {
        project_id: "p-app",
        path: "src/main.rs",
        line: 1,
        column: null,
        switch_to_ide: true,
      }),
    ).toEqual({
      status: 400,
      body: { code: "invalid_input", message: IDE_UNAVAILABLE_REASON },
    });
    expect(
      api.handle("POST", "/api/ide/handoff", {
        thread_id: "t-done",
        project_id: "p-app",
        path: "src/main.rs",
        line: 1,
        end_line: null,
        excerpt: null,
        language: "rust",
        diagnostic: null,
        prompt: null,
      }),
    ).toEqual({
      status: 400,
      body: { code: "invalid_input", message: IDE_UNAVAILABLE_REASON },
    });

    // Reset restores dock to default.
    api.reset();
    expect((api.handle("GET", "/api/ide/status").body as IdeStatus).dock).toBe("docked");

    // Verify end-to-end through installMockFetch + ideApi.status().
    installMockFetch();
    const fetched = await ideApi.status();
    expect(fetched.available).toBe(false);
    expect(fetched.mode).toBe("ade");
    expect(fetched.dock).toBe("docked");
  });

  it("tracks mode, dock, open file, and 204 selection handoff statefully when native host is available", () => {
    const ide = createIdeMock({ available: true });

    const initial = ide.handle("GET", "/api/ide/status", {});
    expect(initial).toEqual({
      status: 200,
      body: {
        available: true,
        mode: "ade",
        dock: "docked",
        host: "rscode-gpui",
        project_id: null,
        worktree_path: null,
        active_file: null,
        reason: null,
      },
    });

    // Switching to IDE mode forces dock to hidden (matching crates/orbyn-host/src/ide.rs).
    const toIde = ide.handle("POST", "/api/ide/mode", { mode: "ide", dock: "docked" });
    expect(toIde?.status).toBe(200);
    expect(toIde?.body).toMatchObject({ mode: "ide", dock: "hidden" });

    // Returning to ADE restores requested dock state.
    const toAde = ide.handle("POST", "/api/ide/mode", { mode: "ade", dock: "docked" });
    expect(toAde?.status).toBe(200);
    expect(toAde?.body).toMatchObject({ mode: "ade", dock: "docked" });

    // Opening a file with switch_to_ide: false keeps mode in ADE while updating active_file & project_id.
    const stayAde = ide.handle("POST", "/api/ide/open", {
      project_id: "p-app",
      path: "src/lib.rs",
      line: 12,
      column: 4,
      switch_to_ide: false,
    });
    expect(stayAde?.status).toBe(200);
    expect(stayAde?.body).toMatchObject({
      mode: "ade",
      dock: "docked",
      project_id: "p-app",
      active_file: { path: "src/lib.rs", line: 12, column: 4 },
    });

    // Opening a file with switch_to_ide omitted switches into IDE mode with dock hidden.
    const switchIde = ide.handle("POST", "/api/ide/open", {
      project_id: null,
      path: "src/main.rs",
      line: 3,
      column: null,
      switch_to_ide: null,
    });
    expect(switchIde?.status).toBe(200);
    expect(switchIde?.body).toMatchObject({
      mode: "ide",
      dock: "hidden",
      project_id: "p-app",
      active_file: { path: "src/main.rs", line: 3, column: null },
    });

    // Selection handoff records the payload and returns 204 with no body (matching crates/orbynd/src/routes/ide/mod.rs).
    const handoffPayload = {
      thread_id: "t-done",
      project_id: "p-app",
      path: "src/main.rs",
      line: 10,
      end_line: 18,
      excerpt: "fn main() {}",
      language: "rust",
      diagnostic: "unused variable",
      prompt: "Explain this warning",
    };
    const handoff = ide.handle("POST", "/api/ide/handoff", handoffPayload);
    expect(handoff).toEqual({ status: 204 });
    expect(ide.lastHandoff()).toEqual(handoffPayload);
    expect(ide.handoffs()).toHaveLength(1);

    // Reset clears recorded handoffs and resets active file/mode.
    ide.reset();
    expect(ide.handoffs()).toHaveLength(0);
    expect(ide.status().active_file).toBeNull();
    expect(ide.status().mode).toBe("ade");
  });

  it("validates paths, line/column bounds, and field limits on /open and /handoff", () => {
    const ide = createIdeMock({ available: true });

    for (const badPath of ["", "   ", "../secret", "src/../../etc/passwd", "/etc/passwd", "C:\\win.ini", "src\\a.rs", "src/a\n.rs"]) {
      const res = ide.handle("POST", "/api/ide/open", {
        project_id: null,
        path: badPath,
        line: 1,
        column: null,
        switch_to_ide: true,
      });
      expect(res?.status, `expected 400 for path ${JSON.stringify(badPath)}`).toBe(400);
    }

    expect(ide.handle("POST", "/api/ide/open", { path: "src/lib.rs", line: 0 })?.status).toBe(400);
    expect(ide.handle("POST", "/api/ide/open", { path: "src/lib.rs", line: 1, column: 0 })?.status).toBe(400);
    expect(ide.handle("POST", "/api/ide/handoff", { path: "src/lib.rs", line: 0 })?.status).toBe(400);
    expect(ide.handle("POST", "/api/ide/handoff", { path: "src/lib.rs", line: 10, end_line: 5 })?.status).toBe(400);
    expect(
      ide.handle("POST", "/api/ide/handoff", { path: "src/lib.rs", line: 1, excerpt: "x".repeat(16_385) })?.status,
    ).toBe(400);
    expect(ide.handle("POST", "/api/ide/mode", { mode: "unknown" })?.status).toBe(400);
  });
});
