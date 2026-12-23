import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Run, Thread } from "../../../../api/types";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useModelStore } from "../../../../product/state/modelStore";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { emptyLog } from "../../../../product/timeline/projection";
import type { ThreadItem } from "../../../../product/timeline/types";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { api } from "../../api";
import { Composer } from "../Composer";
import { installComposerTransport } from "./composerTransport";

const baseThread: Thread = {
  id: "t1",
  project_id: "p",
  title: "Main thread",
  engine: "claude",
  model: "opus",
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "",
  updated_at: "",
};

const run = { id: "r1" } as Run;

const assistantTurn = (runId: string, text: string): ThreadItem => ({
  kind: "message",
  key: `a-${runId}`,
  seq: 2,
  ts: "2026-01-01T00:00:00Z",
  runId,
  role: "assistant",
  text,
  done: true,
});

beforeEach(() => {
  window.location.hash = "#/threads/t1";
  useComposerChips.setState({ chips: {}, reviewDrafts: {} });
  useModelStore.setState(useModelStore.getInitialState(), true);
  useUi.setState({ drafts: {}, toasts: [] });
  useWorkspace.setState({ threads: { t1: baseThread }, approvals: { data: [], error: null, loading: false } });
  useThreadLogs.setState({
    logs: {
      t1: {
        ...emptyLog,
        items: [assistantTurn("run-1", "First answer"), assistantTurn("run-2", "Latest answer")],
      },
    },
  });
  installComposerTransport({ threads: { t1: baseThread }, run });
});

afterEach(() => vi.restoreAllMocks());

describe("/fork slash command", () => {
  it("forks from the latest assistant turn and navigates to the new thread", async () => {
    const forked: Thread = { ...baseThread, id: "t-fork-1", title: "Main thread (fork)" };
    const forkSpy = vi.spyOn(api, "forkThread").mockResolvedValue(forked);
    const patchSpy = vi.spyOn(api, "patchThread");

    useUi.setState({ drafts: { t1: "/fork" } });
    render(<Composer thread={baseThread} engine={null} showContext />);

    await userEvent.type(screen.getByRole("textbox"), "{Enter}");

    await waitFor(() => expect(forkSpy).toHaveBeenCalledExactlyOnceWith("t1", "run-2"));
    expect(patchSpy).not.toHaveBeenCalled();
    await waitFor(() => expect(window.location.hash).toBe("#/threads/t-fork-1"));
    expect(useWorkspace.getState().threads["t-fork-1"]).toEqual(forked);
    expect(useUi.getState().drafts.t1 ?? "").toBe("");
  });

  it("applies an optional title when provided after /fork", async () => {
    const forked: Thread = { ...baseThread, id: "t-fork-2", title: "Main thread (fork)" };
    const renamed: Thread = { ...forked, title: "Investigate auth" };
    const forkSpy = vi.spyOn(api, "forkThread").mockResolvedValue(forked);
    const patchSpy = vi.spyOn(api, "patchThread").mockResolvedValue(renamed);

    useUi.setState({ drafts: { t1: "/fork Investigate auth" } });
    render(<Composer thread={baseThread} engine={null} showContext />);

    await userEvent.type(screen.getByRole("textbox"), "{Enter}");

    await waitFor(() => expect(forkSpy).toHaveBeenCalledExactlyOnceWith("t1", "run-2"));
    await waitFor(() => expect(patchSpy).toHaveBeenCalledExactlyOnceWith("t-fork-2", { title: "Investigate auth" }));
    await waitFor(() => expect(window.location.hash).toBe("#/threads/t-fork-2"));
    expect(useWorkspace.getState().threads["t-fork-2"]?.title).toBe("Investigate auth");
  });

  it("shows an inline error and keeps the draft when there is no turn to fork", async () => {
    const forkSpy = vi.spyOn(api, "forkThread");
    useThreadLogs.setState({ logs: { t1: { ...emptyLog, items: [] } } });
    useUi.setState({ drafts: { t1: "/fork" } });

    render(<Composer thread={baseThread} engine={null} showContext />);
    await userEvent.type(screen.getByRole("textbox"), "{Enter}");

    expect(forkSpy).not.toHaveBeenCalled();
    expect(await screen.findByRole("alert")).toHaveTextContent(/no turn to fork/i);
    expect(useUi.getState().drafts.t1).toBe("/fork");
    expect(window.location.hash).toBe("#/threads/t1");
  });

  it("shows an inline error and toast on fork failure without losing the draft", async () => {
    vi.spyOn(api, "forkThread").mockRejectedValue(new Error("service unavailable"));
    useUi.setState({ drafts: { t1: "/fork retry later" } });

    render(<Composer thread={baseThread} engine={null} showContext />);
    await userEvent.type(screen.getByRole("textbox"), "{Enter}");

    expect(await screen.findByRole("alert")).toHaveTextContent(/Couldn't fork\./);
    expect(useUi.getState().toasts.some((toast) => toast.text.includes("Couldn't fork."))).toBe(true);
    expect(useUi.getState().drafts.t1).toBe("/fork retry later");
    expect(window.location.hash).toBe("#/threads/t1");
  });

  it("prevents re-entry while forking, preserves edited drafts, and skips stale navigation", async () => {
    const forked: Thread = { ...baseThread, id: "t-fork-3", title: "Main thread (fork)" };
    let resolveFork!: (value: Thread) => void;
    const forkSpy = vi.spyOn(api, "forkThread").mockImplementation(
      () => new Promise<Thread>((resolve) => { resolveFork = resolve; }),
    );

    useUi.setState({ drafts: { t1: "/fork" } });
    render(<Composer thread={baseThread} engine={null} showContext />);

    const textbox = screen.getByRole("textbox");
    await userEvent.type(textbox, "{Enter}");
    await userEvent.type(textbox, "{Enter}");
    expect(forkSpy).toHaveBeenCalledTimes(1);

    // User edits the draft and switches away before the fork resolves.
    useUi.getState().setDraft("t1", "new unsent thought");
    window.location.hash = "#/threads/other";
    resolveFork(forked);

    await waitFor(() => expect(useWorkspace.getState().threads["t-fork-3"]).toEqual(forked));
    expect(useUi.getState().drafts.t1).toBe("new unsent thought");
    expect(window.location.hash).toBe("#/threads/other");
  });

  it("surfaces a non-fatal toast if renaming the forked thread fails", async () => {
    const forked: Thread = { ...baseThread, id: "t-fork-4", title: "Main thread (fork)" };
    vi.spyOn(api, "forkThread").mockResolvedValue(forked);
    vi.spyOn(api, "patchThread").mockRejectedValue(new Error("rename denied"));

    useUi.setState({ drafts: { t1: "/fork Custom title" } });
    render(<Composer thread={baseThread} engine={null} showContext />);
    await userEvent.type(screen.getByRole("textbox"), "{Enter}");

    await waitFor(() => expect(window.location.hash).toBe("#/threads/t-fork-4"));
    expect(useUi.getState().toasts.some((toast) => toast.text.includes("couldn't rename it"))).toBe(true);
  });
});
