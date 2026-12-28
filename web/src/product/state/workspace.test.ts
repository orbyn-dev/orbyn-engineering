import { describe, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import * as projectImages from "../projects/projectImages";
import { projects } from "../../../mock/fixtures";
import type { Approval, Project, Thread } from "../../api/types";
import { sameData } from "./workspaceThreadMerge";
import { clearBootPrefetch, useWorkspace } from "./workspace";

const approval = (id: string) => ({ id }) as Approval;

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => (resolve = done));
  return { promise, resolve };
}

describe("workspace store", () => {
  it("never unlocks a lost decision from a stale, background or different approval read", async () => {
    const request = { ...approval("held"), state: "pending" as const, thread_id: "t", run_id: "r" };
    const original = useWorkspace.getState();
    const write = vi.spyOn(api, "decideApproval").mockRejectedValue(new Error());
    const stale = deferred<Approval[]>();
    const read = vi.spyOn(api, "recentApprovals").mockReturnValueOnce(stale.promise)
      .mockResolvedValueOnce([{ ...request, run_id: "other" }]).mockResolvedValue([request]);
    try {
      const firstWrite = original.decideRequest(request, true, false);
      await original.decideRequest(request, false, false);
      expect(write).toHaveBeenCalledTimes(1);
      await firstWrite;
      const first = original.checkDecision(request);
      await original.checkDecision(request);
      stale.resolve([request]);
      await first;
      const overlapping = original.checkDecision(request);
      useWorkspace.setState({ approvals: { data: [{ ...request, detail: { command: "other" } }], loading: false, error: null } });
      await overlapping;
      const background = vi.spyOn(api, "pendingApprovals").mockResolvedValue([request]);
      try { await original.refreshApprovals(); } finally { background.mockRestore(); }
      expect(useWorkspace.getState().decisions.held?.phase).toBe("unknown");
      await original.checkDecision(request);
      expect(useWorkspace.getState().decisions.held).toBeUndefined();
      const lost = original.decideRequest(request, true, false);
      original.putReceipt({ ...request, state: "denied" });
      await lost;
      expect(useWorkspace.getState().decisions.held).toBeUndefined();
    } finally {
      write.mockRestore();
      read.mockRestore();
      useWorkspace.setState(original);
    }
  });

  it("does not accept a different receipt or a previous session’s completion", async () => {
    const request = { ...approval("session"), state: "pending" as const, thread_id: "t", run_id: "r" };
    const original = useWorkspace.getState();
    const write = vi.spyOn(api, "decideApproval").mockResolvedValueOnce({ ...request, state: "allowed", run_id: "other" })
      .mockResolvedValue({ ...request, state: "allowed" });
    try {
      await original.decideRequest(request, true, false);
      expect(useWorkspace.getState().decisions.session?.phase).toBe("unknown");
      clearBootPrefetch();
      expect(useWorkspace.getState().decisions.session).toBeUndefined();
      const stale = original.decideRequest(request, true, false);
      clearBootPrefetch();
      await stale;
      expect(useWorkspace.getState().receipts.session).toBeUndefined();
    } finally { write.mockRestore(); useWorkspace.setState(original); }
  });

  it.each(["icon", "name"] as const)("keeps a committed %s edit when an older project refresh arrives", async (field) => {
    const original: Project = { ...projects[0]!, name: "Before commit", metadata_revision: "4", project_icon: null };
    const peer: Project = { ...original, id: "peer", path: "/peer", name: "Peer" };
    const committed: Project = { ...original, metadata_revision: "5",
      ...(field === "icon" ? { project_icon: { kind: "emoji", emoji: "🚀" } as const } : { name: "Committed name" }) };
    useWorkspace.setState({ projects: { data: [original, peer], error: null, loading: false } });
    const stale = deferred<Project[]>();
    const spy = vi.spyOn(api, "projects").mockReturnValueOnce(stale.promise);
    try {
      const refresh = useWorkspace.getState().refreshProjects();
      useWorkspace.getState().putProject(committed);
      const loadingAtCommit = useWorkspace.getState().projects.loading;
      stale.resolve([original, peer]);
      await refresh;
      expect(useWorkspace.getState().projects).toEqual({ data: [committed, peer], error: null, loading: false });
      expect(loadingAtCommit).toBe(false);
    } finally { spy.mockRestore(); }
  });

  it("keeps a committed deletion when an older project refresh arrives", async () => {
    const removed: Project = { ...projects[0]!, metadata_revision: "4" };
    const peer: Project = { ...removed, id: "peer", path: "/peer", name: "Peer" };
    useWorkspace.setState({ projects: { data: [removed, peer], error: null, loading: false } });
    const stale = deferred<Project[]>();
    const spy = vi.spyOn(api, "projects").mockReturnValueOnce(stale.promise);
    try {
      const refresh = useWorkspace.getState().refreshProjects();
      useWorkspace.getState().dropProject(removed.id);
      const loadingAtCommit = useWorkspace.getState().projects.loading;
      stale.resolve([removed, peer]);
      await refresh;
      expect(useWorkspace.getState().projects).toEqual({ data: [peer], error: null, loading: false });
      expect(loadingAtCommit).toBe(false);
    } finally { spy.mockRestore(); }
  });

  it("ignores a stale response that arrives last", async () => {
    const first = deferred<Approval[]>();
    const second = deferred<Approval[]>();
    const spy = vi
      .spyOn(api, "pendingApprovals")
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise);

    const a = useWorkspace.getState().refreshApprovals();
    const b = useWorkspace.getState().refreshApprovals();
    second.resolve([approval("new")]);
    await b;
    first.resolve([approval("old")]);
    await a;
    expect(useWorkspace.getState().approvals.data?.map((x) => x.id)).toEqual(["new"]);
    spy.mockRestore();
  });

  it("keeps the thread object when a single-thread refresh finds nothing new", async () => {
    const thread = { id: "t-same", title: "Same" } as Thread;
    useWorkspace.setState({ threads: { "t-same": thread }, missingThreads: {} });
    const before = useWorkspace.getState().threads;
    const spy = vi.spyOn(api, "thread").mockResolvedValue({ ...thread });
    await useWorkspace.getState().refreshThread("t-same");
    expect(useWorkspace.getState().threads).toBe(before);
    expect(useWorkspace.getState().threads["t-same"]).toBe(thread);
    spy.mockRestore();
  });

  it("replaces a changed thread and keeps its neighbours", async () => {
    const thread = { id: "t-two", title: "Before" } as Thread;
    const other = { id: "t-three", title: "Other" } as Thread;
    useWorkspace.setState({ threads: { "t-two": thread, "t-three": other }, missingThreads: {} });
    const before = useWorkspace.getState().threads;
    const spy = vi.spyOn(api, "thread").mockResolvedValue({ ...thread, title: "After" });
    await useWorkspace.getState().refreshThread("t-two");
    const after = useWorkspace.getState().threads;
    expect(after).not.toBe(before);
    expect(after["t-two"]?.title).toBe("After");
    expect(after["t-three"]).toBe(other);
    spy.mockRestore();
  });

  it("keeps the last data when a refresh fails", async () => {
    useWorkspace.setState({ approvals: { data: [approval("a")], error: null, loading: false } });
    const spy = vi.spyOn(api, "pendingApprovals").mockRejectedValueOnce(new Error("down"));
    await useWorkspace.getState().refreshApprovals();
    const { data, error } = useWorkspace.getState().approvals;
    expect(data?.map((x) => x.id)).toEqual(["a"]);
    expect(error).not.toBeNull();
    spy.mockRestore();
  });

  it("keeps a decision made during a reconnect read without dropping other pending requests", async () => {
    const pending: Approval = { ...approval("old"), state: "pending", thread_id: "t1", run_id: "r1" };
    const receipt: Approval = { ...pending, state: "allowed" };
    const other = { ...pending, id: "new" };
    useWorkspace.setState({ approvals: { data: [pending], error: null, loading: false }, receipts: {} });
    const stale = deferred<Approval[]>();
    const spy = vi.spyOn(api, "pendingApprovals").mockReturnValueOnce(stale.promise);
    try {
      const refresh = useWorkspace.getState().refreshApprovals();
      useWorkspace.getState().putReceipt(receipt);
      stale.resolve([pending, other]);
      await refresh;
      expect(useWorkspace.getState().approvals.data).toEqual([other]);
      expect(useWorkspace.getState().receipts.old).toEqual(receipt);
    } finally { spy.mockRestore(); }
  });

  it("removes a decided approval from the pending list and keeps the receipt", () => {
    useWorkspace.setState({ approvals: { data: [approval("a")], error: null, loading: false } });
    useWorkspace.getState().putReceipt({ ...approval("a"), state: "allowed" });
    expect(useWorkspace.getState().approvals.data).toEqual([]);
    expect(useWorkspace.getState().receipts.a?.state).toBe("allowed");
  });
});


it("invalidates passive image observations when committed or polled icon metadata changes", async () => {
  const project = { ...projects[0]!, project_icon: null, favicon_path: null };
  useWorkspace.setState({ projects: { data: [project], error: null, loading: false } });
  const invalidateProjectImages = vi.spyOn(projectImages, "invalidateProjectImages");
  useWorkspace.getState().putProject({ ...project, name: "Renamed", metadata_revision: "1" });
  expect(invalidateProjectImages).not.toHaveBeenCalled();
  const icon = { kind: "emoji" as const, emoji: "🚀" };
  useWorkspace.getState().putProject({ ...project, project_icon: icon, metadata_revision: "2" });
  expect(invalidateProjectImages).toHaveBeenCalledExactlyOnceWith(project.id);
  vi.mocked(invalidateProjectImages).mockClear();
  const spy = vi.spyOn(api, "projects").mockResolvedValue([{ ...project, metadata_revision: "3" }]);
  try {
    await useWorkspace.getState().refreshProjects();
    expect(invalidateProjectImages).toHaveBeenCalledExactlyOnceWith(project.id);
    vi.mocked(invalidateProjectImages).mockClear();
    await useWorkspace.getState().refreshProjects();
    expect(invalidateProjectImages).not.toHaveBeenCalled();
  } finally { spy.mockRestore(); invalidateProjectImages.mockRestore(); }
});


it("does not replace a newer committed project with an older mutation response", () => {
  const older: Project = { ...projects[0]!, name: "Before rename", metadata_revision: "4", favicon_path: "brand/icon.svg" };
  const newer: Project = { ...older, name: "After rename", metadata_revision: "5" };
  useWorkspace.setState({ projects: { data: [older], error: null, loading: false } });
  useWorkspace.getState().putProject(newer);
  useWorkspace.getState().putProject(older);
  expect(useWorkspace.getState().projects.data).toEqual([newer]);
});


it("orders committed project revisions exactly above JavaScript's integer range", () => {
  const newer: Project = { ...projects[0]!, name: "Newer", metadata_revision: "9007199254740993" };
  useWorkspace.setState({ projects: { data: [newer], error: null, loading: false } });
  useWorkspace.getState().putProject({ ...newer, name: "Older", metadata_revision: "9007199254740992" });
  expect(useWorkspace.getState().projects.data).toEqual([newer]);
});

it("does not replace observed versioned project metadata with an unversioned reply", () => {
  const newer: Project = { ...projects[0]!, name: "Observed", metadata_revision: "0" };
  useWorkspace.setState({ projects: { data: [newer], error: null, loading: false } });
  useWorkspace.getState().putProject({ ...newer, name: "Unversioned", metadata_revision: undefined });
  expect(useWorkspace.getState().projects.data).toEqual([newer]);
});

describe("visible projects", () => {
  it("leaves the skills library out before the workspace status loads", async () => {
    const { renderHook } = await import("@testing-library/react");
    const { useVisibleProjects } = await import("./workspace");
    const library: Project = { ...projects[0]!, id: "library", path: "/library", name: "Skills library", library: true };
    const mine: Project = { ...projects[0]!, id: "mine", path: "/mine", name: "Mine", library: false };
    useWorkspace.setState({
      projects: { data: [library, mine], error: null, loading: false },
      managed: { data: null, error: null, loading: true },
    });
    const { result } = renderHook(() => useVisibleProjects());
    expect(result.current?.map((project) => project.id)).toEqual(["mine"]);
  });
});

describe("the quick refresh", () => {
  const stub = () => ({
    projects: vi.spyOn(api, "projects").mockResolvedValue([]),
    threads: vi.spyOn(api, "threads").mockResolvedValue([]),
    allThreads: vi.spyOn(api, "allThreads").mockResolvedValue([]),
    workspace: vi.spyOn(api, "workspace").mockResolvedValue({ configured: true, default_url: "", library: null, targets: [] } as never),
    updates: vi.spyOn(api, "updates").mockResolvedValue({ library: {}, app: {}, engines: [], checked_at: null, error: null } as never),
    approvals: vi.spyOn(api, "pendingApprovals").mockResolvedValue([]),
  });

  it("reads projects and approvals but not the Git-backed workspace and update status", async () => {
    // A pending approval is on screen, which keeps the approvals read going (see idle approval polling).
    useWorkspace.setState({ approvals: { data: [approval("a")], error: null, loading: false } });
    const spies = stub();
    try {
      await useWorkspace.getState().refreshAll({ quick: true });
      expect(spies.projects).toHaveBeenCalled();
      expect(spies.approvals).toHaveBeenCalledTimes(1);
      expect(spies.workspace).not.toHaveBeenCalled();
      expect(spies.updates).not.toHaveBeenCalled();
    } finally {
      Object.values(spies).forEach((spy) => spy.mockRestore());
    }
  });

  it("is still the full refresh when asked for no option", async () => {
    const spies = stub();
    try {
      await useWorkspace.getState().refreshAll();
      expect(spies.workspace).toHaveBeenCalledTimes(1);
      expect(spies.updates).toHaveBeenCalledTimes(1);
    } finally {
      Object.values(spies).forEach((spy) => spy.mockRestore());
    }
  });

  it("reads one global thread list on a full refresh instead of one read per project", async () => {
    const a = { ...projects[0]!, id: "a" };
    const b = { ...projects[0]!, id: "b" };
    useWorkspace.setState({ projects: { data: [a, b], error: null, loading: false }, threadIds: {}, threads: {} });
    const spies = stub();
    // refreshAll reads the projects first and replaces the seeded ones with the answer, so the answer carries both.
    spies.projects.mockResolvedValue([a, b]);
    try {
      await useWorkspace.getState().refreshAll();
      expect(Object.keys(useWorkspace.getState().threadIds).sort()).toEqual(["a", "b"]);
      expect(spies.allThreads).toHaveBeenCalledTimes(1);
      expect(spies.threads).not.toHaveBeenCalled();
    } finally {
      Object.values(spies).forEach((spy) => spy.mockRestore());
    }
  });
});

describe("a run that ends", () => {
  it("reads the Git-backed workspace status again, since the agent may have committed or switched branch", async () => {
    const workspace = vi.spyOn(api, "workspace").mockResolvedValue({ configured: true, default_url: "", library: null, targets: [] } as never);
    try {
      const running = { id: "t1", active_run: { id: "r1" } } as never;
      useWorkspace.setState({ threads: { t1: running } });
      expect(workspace).not.toHaveBeenCalled();
      useWorkspace.setState({ threads: { t1: { id: "t1", active_run: null } as never } });
      await vi.waitFor(() => expect(workspace).toHaveBeenCalledTimes(1));
      // A thread that merely changes while idle does not.
      useWorkspace.setState({ threads: { t1: { id: "t1", active_run: null, title: "x" } as never } });
      expect(workspace).toHaveBeenCalledTimes(1);
    } finally {
      workspace.mockRestore();
    }
  });
});

describe("an unchanged poll", () => {
  const project: Project = { ...projects[0]!, metadata_revision: "4" };
  const thread = { id: "t1", project_id: project.id, title: "One", updated_at: "2026-11-10T00:00:00.000Z" } as unknown as Thread;
  const online = () => {
    useWorkspace.setState({
      projects: { data: [project], error: null, loading: false },
      threadIds: { [project.id]: { data: ["t1"], error: null, loading: false } },
      threads: { t1: thread },
      approvals: { data: [], error: null, loading: false },
    });
    const state = useWorkspace.getState();
    return { projects: state.projects, threads: state.threads, threadIds: state.threadIds, approvals: state.approvals };
  };
  const poll = (answer: { projects: Project[]; threads: Thread[]; approvals: Approval[] }) => [
    vi.spyOn(api, "projects").mockResolvedValue(answer.projects),
    vi.spyOn(api, "threads").mockResolvedValue(answer.threads),
    vi.spyOn(api, "allThreads").mockResolvedValue(answer.threads),
    vi.spyOn(api, "pendingApprovals").mockResolvedValue(answer.approvals),
  ];

  it("leaves every object the sidebar reads at the same identity", async () => {
    const before = online();
    const spies = poll({ projects: [{ ...project }], threads: [{ ...thread }], approvals: [] });
    try {
      await useWorkspace.getState().refreshAll({ quick: true });
      const after = useWorkspace.getState();
      expect(after.projects).toBe(before.projects);
      expect(after.threads).toBe(before.threads);
      expect(after.threadIds).toBe(before.threadIds);
      expect(after.approvals).toBe(before.approvals);
    } finally {
      spies.forEach((spy) => spy.mockRestore());
    }
  });

  it("replaces the thread whose content changed and keeps the other", async () => {
    online();
    const second = { ...thread, id: "t2", title: "Two" };
    useWorkspace.setState((state) => ({ threads: { ...state.threads, t2: second } }));
    const before = useWorkspace.getState().threads;
    const spies = poll({ projects: [{ ...project }], threads: [{ ...thread, title: "Renamed" }, { ...second }], approvals: [] });
    try {
      await useWorkspace.getState().refreshAll({ quick: true });
      const after = useWorkspace.getState().threads;
      expect(after).not.toBe(before);
      expect(after.t1?.title).toBe("Renamed");
      expect(after.t2).toBe(second);
    } finally {
      spies.forEach((spy) => spy.mockRestore());
    }
  });

  it("shows loading only while there is nothing on screen", async () => {
    useWorkspace.setState({ projects: { data: null, error: null, loading: false } });
    const first = deferred<Project[]>();
    const spy = vi.spyOn(api, "projects").mockReturnValueOnce(first.promise);
    try {
      const refresh = useWorkspace.getState().refreshProjects();
      expect(useWorkspace.getState().projects.loading).toBe(true);
      first.resolve([project]);
      await refresh;
      const second = deferred<Project[]>();
      spy.mockReturnValueOnce(second.promise);
      const again = useWorkspace.getState().refreshProjects();
      expect(useWorkspace.getState().projects.loading).toBe(false);
      second.resolve([{ ...project }]);
      await again;
      expect(useWorkspace.getState().projects).toEqual({ data: [project], error: null, loading: false });
    } finally {
      spy.mockRestore();
    }
  });

  it("keeps an event's read from taking over a running one, and reads once that one ends", async () => {
    const forced = deferred<never>();
    const calls: boolean[] = [];
    const spy = vi.spyOn(api, "workspace").mockImplementation(((_signal?: AbortSignal, refresh?: boolean) => {
      calls.push(refresh === true);
      return calls.length === 1 ? forced.promise : Promise.reject(new Error("quiet failure"));
    }) as never);
    useWorkspace.setState({ managed: { data: null, error: null, loading: false } });
    const running = useWorkspace.getState().refreshManaged({ force: true });
    expect(useWorkspace.getState().managed.loading).toBe(true);
    await useWorkspace.getState().refreshManaged({ quiet: true });
    expect(calls).toEqual([true]);
    forced.resolve({ marker: 1 } as never);
    await running;
    for (let i = 0; i < 6; i += 1) await Promise.resolve();
    // The person's read landed and stays; the quiet read ran after it and its failure showed nothing.
    expect(calls).toEqual([true, false]);
    expect(useWorkspace.getState().managed).toEqual({ data: { marker: 1 }, error: null, loading: false });
    spy.mockRestore();
  });

  it("shows the error of a forced read that fails, even when an event asked meanwhile", async () => {
    let failForced!: (error: Error) => void;
    const forced = new Promise<never>((_resolve, reject) => (failForced = reject));
    const spy = vi.spyOn(api, "workspace").mockReturnValueOnce(forced).mockResolvedValue({ marker: 2 } as never);
    useWorkspace.setState({ managed: { data: null, error: null, loading: false } });
    const running = useWorkspace.getState().refreshManaged({ force: true });
    await useWorkspace.getState().refreshManaged({ quiet: true });
    failForced(new Error("forced failure"));
    await running;
    expect(useWorkspace.getState().managed.error).not.toBeNull();
    spy.mockRestore();
  });

  it("prevents a stale refreshPolledThreads from reviving active_run cleared by a newer refreshThread", async () => {
    const runningThread: Thread = {
      id: "t-race",
      project_id: "p1",
      title: "Race thread",
      engine: "claude",
      model: null,
      cwd: "/r",
      worktree: null,
      skill_profile: null,
      scratch: false,
      active_run: { id: "r1", state: "running" } as Thread["active_run"],
      last_run_state: null,
      created_at: "",
      updated_at: "",
    };
    const stoppedThread: Thread = { ...runningThread, active_run: null, last_run_state: "cancelled" };
    useWorkspace.setState({
      threads: { "t-race": runningThread },
      threadIds: { p1: { data: ["t-race"], error: null, loading: false } },
    });

    const stalePoll = deferred<Thread[]>();
    const allSpy = vi.spyOn(api, "allThreads").mockReturnValueOnce(stalePoll.promise);
    const singleSpy = vi.spyOn(api, "thread").mockResolvedValueOnce(stoppedThread);
    try {
      const poll = useWorkspace.getState().refreshPolledThreads(["p1"]);
      await useWorkspace.getState().refreshThread("t-race");
      expect(useWorkspace.getState().threads["t-race"]?.active_run).toBeNull();

      stalePoll.resolve([runningThread]);
      await poll;
      expect(useWorkspace.getState().threads["t-race"]?.active_run).toBeNull();
      expect(useWorkspace.getState().threads["t-race"]?.last_run_state).toBe("cancelled");
    } finally {
      allSpy.mockRestore();
      singleSpy.mockRestore();
    }
  });

  it("launches api.projects() and api.allThreads() concurrently in refreshAll and merges non-scratch threads", async () => {
    const pDeferred = deferred<Project[]>();
    const tDeferred = deferred<Thread[]>();
    const pSpy = vi.spyOn(api, "projects").mockReturnValueOnce(pDeferred.promise);
    const tSpy = vi.spyOn(api, "allThreads").mockReturnValueOnce(tDeferred.promise);
    const aSpy = vi.spyOn(api, "pendingApprovals").mockResolvedValue([]);
    useWorkspace.setState({ projects: { data: null, error: null, loading: false }, threadIds: {}, threads: {} });
    try {
      const done = useWorkspace.getState().refreshAll({ quick: true });
      await Promise.resolve();
      // Both requests must be in flight BEFORE projects resolves.
      expect(pSpy).toHaveBeenCalledTimes(1);
      expect(tSpy).toHaveBeenCalledTimes(1);

      const keepThread = { id: "t-keep", project_id: "p1", title: "Keep", scratch: false, active_run: null, updated_at: "2026-12-01T00:00:00Z" } as unknown as Thread;
      const scratchThread = { id: "t-scratch", project_id: "scratch-proj", title: "Scratch", scratch: true, active_run: null, updated_at: "2026-12-01T00:00:00Z" } as unknown as Thread;
      const orphanThread = { id: "t-orphan", project_id: "removed", title: "Orphan", scratch: false, active_run: null, updated_at: "2026-12-01T00:00:00Z" } as unknown as Thread;
      tDeferred.resolve([keepThread, scratchThread, orphanThread]);
      pDeferred.resolve([{ ...projects[0]!, id: "p1" }]);
      await done;

      expect(useWorkspace.getState().threadIds.p1?.data).toEqual(["t-keep"]);
      expect(useWorkspace.getState().threads["t-keep"]).toBeDefined();
      expect(useWorkspace.getState().threads["t-scratch"]).toBeDefined();
      expect(useWorkspace.getState().threads["t-orphan"]).toBeUndefined();
    } finally {
      pSpy.mockRestore();
      tSpy.mockRestore();
      aSpy.mockRestore();
    }
  });
});

describe("unchanged payload notification guards", () => {
  it("produces 0 store notifications for unchanged refreshManaged, refreshUpdates, refreshEngines, and putThread", async () => {
    const managedPayload = { configured: true, default_url: "https://example.test", library: null, targets: [] };
    const updatesPayload = { library: {}, app: {}, engines: [], checked_at: null, error: null };
    const enginesPayload = [{ id: "codex", name: "Codex", installed: true }];
    const threadPayload = {
      id: "t-guard",
      project_id: "p-guard",
      title: "Guard",
      engine: "codex",
      model: null,
      cwd: "/tmp",
      worktree: null,
      skill_profile: null,
      scratch: false,
      active_run: null,
      last_run_state: null,
      created_at: "2026-12-01T00:00:00Z",
      updated_at: "2026-12-01T00:00:00Z",
    } as Thread;
    useWorkspace.setState({
      managed: { data: managedPayload as never, error: null, loading: false },
      updates: { data: updatesPayload as never, error: null, loading: false },
      engines: { data: enginesPayload as never, error: null, loading: false },
      threads: { "t-guard": threadPayload },
      threadIds: { "p-guard": { data: ["t-guard"], error: null, loading: false } },
    });
    const spies = [
      vi.spyOn(api, "workspace").mockResolvedValue(structuredClone(managedPayload) as never),
      vi.spyOn(api, "updates").mockResolvedValue(structuredClone(updatesPayload) as never),
      vi.spyOn(api, "engines").mockResolvedValue(structuredClone(enginesPayload) as never),
    ];
    const listener = vi.fn();
    const unsub = useWorkspace.subscribe(listener);
    try {
      await useWorkspace.getState().refreshManaged();
      await useWorkspace.getState().refreshManaged({ quiet: true });
      await useWorkspace.getState().refreshUpdates();
      await useWorkspace.getState().refreshEngines();
      useWorkspace.getState().putThread({ ...threadPayload });
      expect(listener).not.toHaveBeenCalled();

      useWorkspace.getState().putThread({ ...threadPayload, title: "Updated" });
      expect(listener).toHaveBeenCalledTimes(1);
    } finally {
      unsub();
      spies.forEach((spy) => spy.mockRestore());
    }
  });

  it("distinguishes mismatched undefined keys and compares Date values in sameData", () => {
    expect(sameData({ a: undefined }, { b: undefined })).toBe(false);
    expect(sameData({ a: undefined }, { a: undefined })).toBe(true);
    expect(sameData(new Date("2026-12-01T00:00:00Z"), new Date("2026-12-01T00:00:00Z"))).toBe(true);
    expect(sameData(new Date("2026-12-01T00:00:00Z"), new Date("2026-12-02T00:00:00Z"))).toBe(false);
    expect(sameData(new Date("2026-12-01T00:00:00Z"), { time: 1 })).toBe(false);
  });
});
