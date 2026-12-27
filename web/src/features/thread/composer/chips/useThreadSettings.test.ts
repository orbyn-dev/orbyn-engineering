import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../../api/types";
import { ApiFailure } from "../../../../api/client";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { api } from "../../api";
import { useThreadSettings } from "./useThreadSettings";

const thread: Thread = {
  id: "t",
  project_id: "p",
  title: "Thread",
  engine: "claude",
  model: "sonnet",
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  created_at: "",
  updated_at: "",
  scratch: false,
};

const changed = (title: string): Thread => ({ ...thread, title });

function setup() {
  const setError = vi.fn((_message: string | null) => undefined);
  const { result } = renderHook(() => useThreadSettings(thread, setError));
  return { result, setError };
}

beforeEach(() => {
  useWorkspace.setState({ threads: { t: thread } });
  useUi.setState({ lastModel: null });
});
afterEach(() => vi.restoreAllMocks());

it("changes access, reports its failure and puts the service's answer in the workspace", async () => {
  const updated = changed("Access changed");
  const patch = vi.spyOn(api, "patchThread").mockResolvedValue(updated);
  const { result, setError } = setup();
  await act(async () => result.current.setAccess("full_access"));
  expect(setError).toHaveBeenNthCalledWith(1, null);
  expect(patch).toHaveBeenCalledWith("t", { permission_mode: "full_access" });
  expect(useWorkspace.getState().threads.t).toBe(updated);
  expect(setError).toHaveBeenCalledTimes(1);

  patch.mockRejectedValueOnce(new ApiFailure("denied", "Not allowed.", 403));
  await act(async () => result.current.setAccess("auto"));
  expect(setError).toHaveBeenLastCalledWith("Couldn't change access. Not allowed.");
});

it("changes effort and remembers it for the next thread", async () => {
  const updated = { ...thread, effort: "high" };
  const patch = vi.spyOn(api, "patchThread").mockResolvedValue(updated);
  const { result, setError } = setup();
  await act(async () => result.current.setEffort("high"));
  expect(patch).toHaveBeenCalledWith("t", { effort: "high" });
  expect(useWorkspace.getState().threads.t).toEqual(updated);
  expect(useUi.getState().lastModel).toEqual({ engine: "claude", model: "sonnet", effort: "high" });
  expect(setError).toHaveBeenCalledTimes(1);
});

it("reports a failed effort change without remembering it", async () => {
  vi.spyOn(api, "patchThread").mockRejectedValue(new ApiFailure("denied", "Not allowed.", 403));
  const { result, setError } = setup();
  await act(async () => result.current.setEffort("high"));
  expect(setError).toHaveBeenLastCalledWith("Couldn't change the effort. Not allowed.");
  expect(useUi.getState().lastModel).toBeNull();
});

it("picks a model on the same engine, keeps the returned effort and remembers the choice", async () => {
  const updated = { ...thread, model: "opus", effort: "high" };
  const patch = vi.spyOn(api, "patchThread").mockResolvedValue(updated);
  const switchEngine = vi.spyOn(api, "switchEngine");
  const { result, setError } = setup();
  await act(async () => result.current.pickModel({ engine: "claude", model: "opus" }));
  expect(patch).toHaveBeenCalledWith("t", { model: "opus" });
  expect(switchEngine).not.toHaveBeenCalled();
  expect(useWorkspace.getState().threads.t).toEqual(updated);
  expect(useUi.getState().lastModel).toEqual({ engine: "claude", model: "opus", effort: "high" });
  expect(setError).toHaveBeenCalledTimes(1);
});

it("clears a same-engine model with an empty patch and remembers the null effort", async () => {
  const updated = { ...thread, model: null, effort: undefined };
  const patch = vi.spyOn(api, "patchThread").mockResolvedValue(updated);
  const { result } = setup();
  await act(async () => result.current.pickModel({ engine: "claude", model: null }));
  expect(patch).toHaveBeenCalledWith("t", {});
  expect(useUi.getState().lastModel).toEqual({ engine: "claude", model: null, effort: null });
});

it("switches engines through the switch route and remembers the new engine's effort", async () => {
  const updated = { ...thread, engine: "codex", model: "gpt-5", effort: "medium" };
  const patch = vi.spyOn(api, "patchThread");
  const switchEngine = vi.spyOn(api, "switchEngine").mockResolvedValue(updated);
  const { result } = setup();
  await act(async () => result.current.pickModel({ engine: "codex", model: "gpt-5" }));
  expect(switchEngine).toHaveBeenCalledWith("t", "codex", "gpt-5");
  expect(patch).not.toHaveBeenCalled();
  expect(useWorkspace.getState().threads.t).toEqual(updated);
  expect(useUi.getState().lastModel).toEqual({ engine: "codex", model: "gpt-5", effort: "medium" });
});

it("reports a failed model change without writing it", async () => {
  vi.spyOn(api, "switchEngine").mockRejectedValue(new Error("offline"));
  const { result, setError } = setup();
  await act(async () => result.current.pickModel({ engine: "codex", model: "gpt-5" }));
  expect(setError).toHaveBeenLastCalledWith("Couldn't change the model. Something went wrong.");
  expect(useWorkspace.getState().threads.t).toBe(thread);
  expect(useUi.getState().lastModel).toBeNull();
});

it("exposes the workspace's putThread", () => {
  const updated = { ...thread, title: "Renamed" };
  const { result } = setup();
  act(() => result.current.putThread(updated));
  expect(useWorkspace.getState().threads.t).toBe(updated);
});

it("asks before resetting a hidden legacy effort and clears both keys in the model patch", async () => {
  const original = { ...thread, engine: "orbyn-harness", model: "one:A", options: { "config:reasoning_effort": "high" } };
  const next = { engine: original.engine, model: "two:B" };
  const patch = vi.spyOn(api, "patchThread").mockResolvedValue({ ...original, ...next, options: {} });
  useModelStore.setState({ byEngine: { [next.engine]: {
    engine: next.engine, favorites: [], checked_at: "", error: null, source: "engine",
    models: [{ id: next.model, label: "B", options: [], description: null, custom: false, is_default: true }],
  } } });
  const { result } = renderHook(() => useThreadSettings(original, vi.fn()));
  await act(async () => result.current.pickModel(next));
  expect(patch).not.toHaveBeenCalled();
  act(() => result.current.effortReset!.onClose());
  expect(patch).not.toHaveBeenCalled();
  await act(async () => result.current.pickModel(next));
  await act(async () => result.current.effortReset!.onConfirm());
  expect(patch).toHaveBeenCalledWith("t", { model: "two:B", effort: "", options: { "config:reasoning_effort": "" } });
});
