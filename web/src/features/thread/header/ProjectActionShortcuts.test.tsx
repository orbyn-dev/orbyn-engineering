import { act, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import type { ProjectFileView } from "../../../api/types";
import * as projectAction from "../../../product/composer/runProjectAction";
import { runHandlers } from "../../../product/shell/shortcuts";
import { useUi } from "../../../product/state/ui";
import * as threadApi from "../api";
import { ProjectActionShortcuts } from "./ProjectActionShortcuts";

const script: ProjectFileView["scripts"][number] = {
  id: "dev",
  name: "dev",
  command: "vite --port 5173",
  icon: null,
  run_on_worktree_create: false,
  async: false,
  run_on_settle: false,
  preview_url: null,
  auto_open_preview: false,
};

const view = (scripts: ProjectFileView["scripts"]): ProjectFileView => ({ path: null, file: null, problem: null, scripts });

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

async function loaded(list: { mock: { calls: readonly unknown[] } }) {
  await waitFor(() => expect(list.mock.calls.length).toBeGreaterThan(0));
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

beforeEach(() => {
  window.location.hash = "#/threads/t";
});

afterEach(() => vi.restoreAllMocks());

it("runs a loaded action through its own command and skips scripts without an id", async () => {
  const list = vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue(view([script, { ...script, id: null, name: "no-id" }]));
  const run = vi.spyOn(projectAction, "runProjectAction").mockResolvedValue(undefined);
  render(<ProjectActionShortcuts threadId="t" />);
  await loaded(list);
  await waitFor(() => expect(runHandlers("script.dev.run")).toBe(true));
  await waitFor(() => expect(run).toHaveBeenCalledWith("t", script));
  expect(runHandlers("script.no-id.run")).toBe(false);
});

it("takes one pending action at a time while its script list is read", async () => {
  const pending = deferred<ProjectFileView>();
  const list = vi.spyOn(threadApi, "listThreadScripts")
    .mockResolvedValueOnce(view([script]))
    .mockReturnValueOnce(pending.promise);
  const run = vi.spyOn(projectAction, "runProjectAction").mockResolvedValue(undefined);
  render(<ProjectActionShortcuts threadId="t" />);
  await loaded(list);
  await waitFor(() => expect(runHandlers("script.dev.run")).toBe(true));
  expect(runHandlers("script.dev.run")).toBe(true);
  expect(list).toHaveBeenCalledTimes(2);
  await act(async () => pending.resolve(view([script])));
  await waitFor(() => expect(run).toHaveBeenCalledTimes(1));
});

it("can run an action before the catalog has loaded, and does nothing when the script is absent", async () => {
  const initial = deferred<ProjectFileView>();
  const list = vi.spyOn(threadApi, "listThreadScripts")
    .mockReturnValueOnce(initial.promise)
    .mockResolvedValueOnce(view([script]));
  const run = vi.spyOn(projectAction, "runProjectAction").mockResolvedValue(undefined);
  render(<ProjectActionShortcuts threadId="t" />);
  await waitFor(() => expect(list).toHaveBeenCalledTimes(1));
  expect(runHandlers("projectActions.pending", "script.missing.run")).toBe(true);
  expect(runHandlers("projectActions.pending")).toBe(false);
  expect(runHandlers("projectActions.pending", "not-a-command")).toBe(false);
  await act(async () => initial.resolve(view([script])));
  await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(run).not.toHaveBeenCalled();
});

it("keeps the pending shortcut available only while a ready catalog refreshes, then runs the chosen script", async () => {
  const refresh = deferred<ProjectFileView>();
  const list = vi.spyOn(threadApi, "listThreadScripts")
    .mockResolvedValueOnce(view([script]))
    .mockReturnValueOnce(refresh.promise)
    .mockResolvedValueOnce(view([script]));
  const run = vi.spyOn(projectAction, "runProjectAction").mockResolvedValue(undefined);
  render(<ProjectActionShortcuts threadId="t" />);
  await loaded(list);
  expect(runHandlers("projectActions.pending", "script.dev.run")).toBe(false);
  expect(runHandlers("projectActions.pending", "not-a-command")).toBe(false);
  expect(runHandlers("projectActions.reload")).toBe(true);
  await waitFor(() => expect(runHandlers("projectActions.pending", "script.dev.run")).toBe(true));
  await waitFor(() => expect(list).toHaveBeenCalledTimes(3));
  await waitFor(() => expect(run).toHaveBeenCalledWith("t", script));
  await act(async () => refresh.resolve(view([script])));
});

it("reads the scripts again when the window gains focus", async () => {
  const list = vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue(view([script]));
  render(<ProjectActionShortcuts threadId="t" />);
  await loaded(list);
  expect(list).toHaveBeenCalledTimes(1);
  act(() => { window.dispatchEvent(new Event("focus")); });
  await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
});

it("stays inactive off the thread's route", async () => {
  const pending = deferred<ProjectFileView>();
  const list = vi.spyOn(threadApi, "listThreadScripts")
    .mockResolvedValueOnce(view([script]))
    .mockReturnValueOnce(pending.promise);
  const run = vi.spyOn(projectAction, "runProjectAction").mockResolvedValue(undefined);
  render(<ProjectActionShortcuts threadId="t" />);
  await loaded(list);
  await waitFor(() => expect(runHandlers("script.dev.run")).toBe(true));
  window.location.hash = "#/threads/other";
  act(() => { window.dispatchEvent(new Event("hashchange")); });
  expect(runHandlers("script.dev.run")).toBe(false);
  await act(async () => pending.resolve(view([script])));
  expect(run).not.toHaveBeenCalled();
});

it("stays inactive under an open dialog and works again when it closes", async () => {
  const list = vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue(view([script]));
  const run = vi.spyOn(projectAction, "runProjectAction").mockResolvedValue(undefined);
  render(<ProjectActionShortcuts threadId="t" />);
  await loaded(list);
  const dialog = document.createElement("dialog");
  dialog.setAttribute("open", "");
  document.body.append(dialog);
  expect(runHandlers("script.dev.run")).toBe(false);
  dialog.remove();
  await waitFor(() => expect(runHandlers("script.dev.run")).toBe(true));
  await waitFor(() => expect(run).toHaveBeenCalled());
});

it("drops a run whose script list arrives after the route changed", async () => {
  const pending = deferred<ProjectFileView>();
  vi.spyOn(threadApi, "listThreadScripts")
    .mockResolvedValueOnce(view([script]))
    .mockReturnValueOnce(pending.promise);
  const run = vi.spyOn(projectAction, "runProjectAction").mockResolvedValue(undefined);
  render(<ProjectActionShortcuts threadId="t" />);
  await waitFor(() => expect(runHandlers("script.dev.run")).toBe(true));
  window.location.hash = "#/threads/other";
  act(() => { window.dispatchEvent(new Event("hashchange")); });
  await act(async () => pending.resolve(view([script])));
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(run).not.toHaveBeenCalled();
});

it("drops a run whose script list arrives after the screen unmounts", async () => {
  const pending = deferred<ProjectFileView>();
  vi.spyOn(threadApi, "listThreadScripts")
    .mockResolvedValueOnce(view([script]))
    .mockReturnValueOnce(pending.promise);
  const run = vi.spyOn(projectAction, "runProjectAction").mockResolvedValue(undefined);
  const screen = render(<ProjectActionShortcuts threadId="t" />);
  await waitFor(() => expect(runHandlers("script.dev.run")).toBe(true));
  screen.unmount();
  await act(async () => pending.resolve(view([script])));
  expect(run).not.toHaveBeenCalled();
});

it("says an action could not run when the script list fails", async () => {
  const list = vi.spyOn(threadApi, "listThreadScripts")
    .mockResolvedValueOnce(view([script]))
    .mockRejectedValueOnce(new ApiFailure("offline", "The service is offline.", 503));
  const run = vi.spyOn(projectAction, "runProjectAction").mockResolvedValue(undefined);
  render(<ProjectActionShortcuts threadId="t" />);
  await loaded(list);
  await waitFor(() => expect(runHandlers("script.dev.run")).toBe(true));
  await waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toBe("Couldn't run that action. The service is offline."));
  expect(run).not.toHaveBeenCalled();
});

it("reuses an empty shortcut catalog on return but reloads it for an explicit change", async () => {
  const list = vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue(view([]));
  const mount = () => render(<ProjectActionShortcuts threadId="t" />);
  const first = mount();
  await loaded(list);
  first.unmount();
  mount();
  await loaded(list);
  expect(list).toHaveBeenCalledTimes(1);
  list.mockResolvedValue(view([script]));
  await act(async () => { runHandlers("projectActions.reload"); });
  expect(list).toHaveBeenCalledTimes(2);
});
