import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../../api/types";
import * as navigation from "../../../../product/state/navigation/codeNavigation";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { api } from "../../api";
import { FileView } from "../FileView";

const path = "src/shared.ts";
const resolved = { cwd: "/a", checkout_path: path, repository_path: path };

function file(threadId: string, repoId?: string) {
  return <FileView file={{ path, status: "modified", additions: 1, deletions: 0, patch: "" }}
    threadId={threadId} repoId={repoId} origin="worktree" lines={[]} needle="" current={null}
    full split={false} onShowAll={() => {}} canRender={false} />;
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

beforeEach(() => {
  useWorkspace.setState({ threads: {
    a: { id: "a", project_id: "first", cwd: "/a" } as Thread,
    b: { id: "b", project_id: "second", cwd: "/b" } as Thread,
  } });
  useUi.setState({ panelTab: "diff", panelTabOrder: ["diff"], toasts: [] });
});

afterEach(() => { vi.restoreAllMocks(); });

it.each(["success", "failure"])("ignores late secondary-repo path %s after switching threads and back", async outcome => {
  const user = userEvent.setup();
  const read = deferred<typeof resolved>();
  const resolve = vi.spyOn(api, "resolveThreadPath").mockReturnValueOnce(read.promise);
  const view = render(file("a", "lib"));
  await user.click(screen.getByRole("button", { name: "Open in External Editor" }));
  expect(resolve).toHaveBeenCalledOnce();
  view.rerender(file("b", "lib"));
  view.rerender(file("a", "lib"));
  await act(async () => {
    if (outcome === "success") read.resolve(resolved);
    else read.reject(new Error("old checkout"));
  });
  expect(useUi.getState()).toMatchObject({ panelTab: "diff", panelTabOrder: ["diff"], toasts: [] });
});

it("does not launch the old editor when discovery finishes after leaving Changes", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "resolveThreadPath").mockResolvedValue(resolved);
  const list = deferred<Awaited<ReturnType<typeof api.editors>>>();
  const editors = vi.spyOn(api, "editors").mockReturnValue(list.promise);
  const launch = vi.spyOn(api, "openInEditor").mockResolvedValue(undefined);
  const view = render(file("a"));
  await user.click(screen.getByRole("button", { name: "Open in External Editor" }));
  expect(editors).toHaveBeenCalledOnce();
  view.unmount();
  await act(async () => { list.resolve([{ id: "vscode", name: "VS Code", file_manager: false, launch_style: "goto" }]); });
  expect(launch).not.toHaveBeenCalled();
});

it("does not switch to Code after the changed file belongs to a different thread", async () => {
  const user = userEvent.setup();
  const read = deferred<typeof resolved>();
  const resolve = vi.spyOn(api, "resolveThreadPath").mockReturnValueOnce(read.promise);
  const open = vi.spyOn(navigation, "openCodeLocation").mockResolvedValue(undefined);
  const view = render(file("a"));
  await user.click(screen.getByRole("button", { name: "Actions for " + path }));
  await user.click(await screen.findByRole("menuitem", { name: "Open in Code" }));
  expect(resolve).toHaveBeenCalledOnce();
  view.rerender(file("b"));
  await act(async () => { read.resolve(resolved); });
  expect(open).not.toHaveBeenCalled();
});
