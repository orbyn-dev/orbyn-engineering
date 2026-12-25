import { screen } from "@testing-library/react";
import { vi } from "vitest";
import { api } from "../../../../api/client";
import { pullsApi } from "../../../../api/pulls";
import type { FileDiff } from "../../../../api/types";
import { useWorkspace } from "../../../../product/state/workspace";
import * as panelsApi from "../../api";

export const DIFF_HEADER = "diff --git a/auth/redirect.ts b/auth/redirect.ts\nindex 1111111..2222222 100644\n--- a/auth/redirect.ts\n+++ b/auth/redirect.ts\n";
export const DIFF_HUNK_1 = "@@ -14,3 +14,4 @@ after(req)\n export function after(req) {\n-  return \"/home\"\n+  const next = req.query.next\n+  return inside(next) ? next : \"/\"\n }\n";
export const DIFF_DISK = `${"// filler\n".repeat(13)}export function after(req) {\n  const next = req.query.next\n  return inside(next) ? next : "/"\n}\n`;

export const DIFF_READY = { timeout: 3000 } as const;
export const awaitDiffPatch = () => screen.findByRole("group", { name: "Patch" }, DIFF_READY);

export function setupDiffTestSpies(options: {
  width?: number;
  projectId?: string;
  diffImpl: (threadId: string, signal?: AbortSignal, scope?: string) => Promise<FileDiff[]>;
  withUnstage?: boolean;
}) {
  const diff = vi.spyOn(api, "diff").mockImplementation(options.diffImpl);
  vi.spyOn(api, "checkpoints").mockResolvedValue([]);
  vi.spyOn(api, "commits").mockResolvedValue([]);
  vi.spyOn(api, "jjStatus").mockResolvedValue(null);
  vi.spyOn(api, "branches").mockResolvedValue([{ name: "fix/login", current: true, remote: false }]);
  vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
  vi.spyOn(api, "resolveThreadPath").mockResolvedValue({ cwd: "/repo", checkout_path: "auth/redirect.ts", repository_path: "auth/redirect.ts" });
  const read = vi.spyOn(panelsApi, "readThreadFile").mockResolvedValue({ path: "auth/redirect.ts", content: DIFF_DISK, revision: "r1", size: DIFF_DISK.length, binary: false, truncated: false, max_bytes: 1048576, read_only: false });
  const save = vi.spyOn(panelsApi, "saveThreadFile").mockResolvedValue({ revision: "r2" } as never);
  const unstage = options.withUnstage ? vi.spyOn(panelsApi, "unstageThreadHunk").mockResolvedValue(undefined) : undefined;
  useWorkspace.setState({
    threads: {
      t: {
        id: "t",
        ...(options.projectId ? { project_id: options.projectId } : {}),
        cwd: "/repo",
        active_run: null,
        worktree: { path: "/repo", branch: "fix/login", base: "main" },
      } as never,
    },
  });
  if (options.width) {
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const width = this.classList.contains("x2-pbody") ? options.width! : 0;
      return { width, height: 0, top: 0, left: 0, right: width, bottom: 0, x: 0, y: 0, toJSON: () => ({}) };
    });
  }
  return { diff, read, save, unstage };
}
