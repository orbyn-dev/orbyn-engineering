import { describe, expect, it, vi } from "vitest";
import type { Approval, Project, Thread } from "../../api/types";
import { projects } from "../../../mock/fixtures";
import { useWorkspace } from "./workspace";

const project = (id: string): Project => ({ ...projects[0]!, id });
const thread = (id: string, projectId: string, title = id, scratch = false): Thread =>
  ({ id, project_id: projectId, title, scratch } as Thread);
const ready = <T,>(data: T) => ({ data, error: null, loading: false });

type Handler<T> = () => T | Promise<T>;
interface PollingHandlers {
  projects?: Handler<Project[]>;
  allThreads?: Handler<Thread[]>;
  threads?: (projectId: string) => Thread[] | Promise<Thread[]>;
  pendingApprovals?: Handler<Approval[]>;
}

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });

function stubPollingFetch(initial: PollingHandlers) {
  const handlers: PollingHandlers = { ...initial };
  const counts = { projects: 0, allThreads: 0, threads: 0, pendingApprovals: 0 };
  const run = async <T,>(fn: () => T | Promise<T>): Promise<Response> => {
    try {
      return json(await fn());
    } catch (err) {
      return json({ code: "unavailable", message: err instanceof Error ? err.message : "unavailable" }, 503);
    }
  };
  vi.stubGlobal("fetch", async (input: string | URL | Request): Promise<Response> => {
    const raw = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const url = new URL(raw, "http://localhost");
    if (url.pathname === "/api/projects") {
      counts.projects += 1;
      return handlers.projects ? run(handlers.projects) : json([]);
    }
    if (url.pathname === "/api/threads") {
      const projectId = url.searchParams.get("project_id");
      if (projectId !== null) {
        counts.threads += 1;
        return handlers.threads ? run(() => handlers.threads!(projectId)) : json([]);
      }
      counts.allThreads += 1;
      return handlers.allThreads ? run(handlers.allThreads) : json([]);
    }
    if (url.pathname === "/api/approvals" && url.searchParams.get("state") === "pending") {
      counts.pendingApprovals += 1;
      return handlers.pendingApprovals ? run(handlers.pendingApprovals) : json([]);
    }
    throw new Error(`unexpected fetch ${raw}`);
  });
  return { counts, handlers };
}

describe("consolidated thread polling", () => {
  it("does not roll back local membership changes while waiting for projects", async () => {
    let release!: (data: Project[]) => void;
    const catalog = new Promise<Project[]>((done) => { release = done; });
    const deleted = thread("gone", "b");
    const rows = [project("a"), project("b")];
    useWorkspace.setState({
      projects: ready(rows), threadIds: { a: ready([]), b: ready(["gone"]) },
      threads: { gone: deleted }, approvals: ready([]),
    });
    const server = stubPollingFetch({ projects: () => catalog, allThreads: () => [deleted] });
    const poll = useWorkspace.getState().refreshAll({ quick: true });
    await vi.waitFor(() => expect(server.counts.allThreads).toBe(1));
    useWorkspace.getState().putThread(thread("created", "a"));
    useWorkspace.getState().dropThread(deleted);
    release(rows);
    await poll;
    expect(useWorkspace.getState().threadIds.a?.data).toEqual(["created"]);
    expect(useWorkspace.getState().threadIds.b?.data).toEqual([]);
    expect(useWorkspace.getState().threads.gone).toBeUndefined();
  });

  it("starts the global list before the catalog resolves and preserves newer project reads", async () => {
    let release!: (data: Project[]) => void;
    const catalog = new Promise<Project[]>((done) => { release = done; });
    useWorkspace.setState({ projects: ready([]), threadIds: {}, threads: {}, approvals: ready([]) });
    const server = stubPollingFetch({
      projects: () => catalog,
      allThreads: () => [thread("old", "a"), thread("other", "b")],
      threads: () => [thread("new", "a")],
    });
    const poll = useWorkspace.getState().refreshAll({ quick: true });
    try {
      await vi.waitFor(() => expect(server.counts.allThreads).toBe(1));
      await useWorkspace.getState().refreshThreads("a");
    } finally {
      release([project("a"), project("b")]);
      await poll;
    }
    expect(useWorkspace.getState().threadIds.a?.data).toEqual(["new"]);
    expect(useWorkspace.getState().threadIds.b?.data).toEqual(["other"]);
  });

  it("uses one list, preserving project order, empty projects, scratch and stable references", async () => {
    const a = project("a"), b = project("b"), empty = project("empty");
    const one = thread("one", "a"), two = thread("two", "a"), other = thread("other", "b");
    const scratch = thread("scratch", "hidden", "scratch", true);
    useWorkspace.setState({ projects: ready([a, b, empty]), threadIds: {}, threads: {}, approvals: ready([]) });
    const server = stubPollingFetch({
      projects: () => [a, b, empty],
      pendingApprovals: () => [],
      allThreads: () => [two, other, scratch, one],
    });
    await useWorkspace.getState().refreshAll({ quick: true });
    let state = useWorkspace.getState();
    expect(server.counts.allThreads).toBe(1);
    expect(server.counts.threads).toBe(0);
    expect(state.threadIds.a?.data).toEqual(["two", "one"]);
    expect(state.threadIds.b?.data).toEqual(["other"]);
    expect(state.threadIds.empty?.data).toEqual([]);
    expect(state.threads.scratch).toEqual(scratch);
    const before = { threads: state.threads, ids: state.threadIds };
    await useWorkspace.getState().refreshAll({ quick: true });
    state = useWorkspace.getState();
    expect(state.threads).toBe(before.threads);
    expect(state.threadIds).toBe(before.ids);
  });

  it("falls back to independent project reads on global failure, preserving project errors and scratch", async () => {
    const a = project("a"), b = project("b");
    const old = thread("old", "b"), scratch = thread("scratch", "hidden", "scratch", true);
    useWorkspace.setState({ projects: ready([a, b]), threadIds: { b: ready(["old"]) }, threads: { old, scratch }, approvals: ready([]) });
    const server = stubPollingFetch({
      projects: () => [a, b],
      pendingApprovals: () => [],
      allThreads: () => Promise.reject(new Error("unavailable")),
      threads: (id) => (id === "a" ? [thread("fresh", "a")] : Promise.reject(new Error("failed"))),
    });
    await useWorkspace.getState().refreshAll({ quick: true });
    const state = useWorkspace.getState();
    expect(server.counts.threads).toBe(2);
    expect(state.threadIds.a?.data).toEqual(["fresh"]);
    expect(state.threadIds.b?.data).toEqual(["old"]);
    expect(state.threadIds.b?.error).not.toBeNull();
    expect(state.threads.scratch).toBe(scratch);
  });

  it("bounds fallback reads, starts approvals before they settle and skips superseded queued projects", async () => {
    const projects = Array.from({ length: 9 }, (_, i) => project(String(i)));
    useWorkspace.setState({ projects: ready(projects), threadIds: {}, threads: {}, approvals: ready([]) });
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    const seen: string[] = [];
    const server = stubPollingFetch({
      projects: () => projects,
      allThreads: () => Promise.reject(new Error("unavailable")),
      threads: async (id) => {
        seen.push(id);
        if (id !== "8") await gate;
        return [thread(id, id)];
      },
    });
    const pending = useWorkspace.getState().refreshAll({ quick: true });
    try {
      await vi.waitFor(() => expect(seen).toEqual(["0", "1", "2", "3"]));
      expect(server.counts.pendingApprovals).toBe(1);
      await useWorkspace.getState().refreshThreads("8");
    } finally {
      release();
      await pending;
    }
    expect(seen.sort()).toEqual(projects.map(({ id }) => id));
    expect(server.counts.pendingApprovals).toBe(1);
    expect(useWorkspace.getState().threadIds["8"]?.data).toEqual(["8"]);
  });

  it("publishes one coherent update for a poll covering many loaded projects", async () => {
    const projects = Array.from({ length: 30 }, (_, i) => project(String(i)));
    const ids = projects.map(({ id }) => id);
    useWorkspace.setState({ projects: ready(projects), threadIds: Object.fromEntries(ids.map((id) => [id, ready([])])), threads: {} });
    stubPollingFetch({ allThreads: () => ids.map((id) => thread(id, id)) });
    const changed = vi.fn();
    const unsubscribe = useWorkspace.subscribe(changed);
    try {
      await useWorkspace.getState().refreshPolledThreads(ids);
      expect(changed).toHaveBeenCalledTimes(1);
      expect(Object.keys(useWorkspace.getState().threads)).toHaveLength(ids.length);
    } finally { unsubscribe(); }
  });

  it("does not replace a newer project refresh with a late global result", async () => {
    const a = project("a"), b = project("b");
    useWorkspace.setState({ projects: ready([a, b]), threadIds: {}, threads: {}, approvals: ready([]) });
    let resolve!: (threads: Thread[]) => void;
    const waiting = new Promise<Thread[]>((done) => { resolve = done; });
    const server = stubPollingFetch({
      projects: () => [a, b],
      pendingApprovals: () => [],
      allThreads: () => waiting,
      threads: () => [thread("new", "a")],
    });
    const poll = useWorkspace.getState().refreshAll({ quick: true });
    await vi.waitFor(() => expect(server.counts.allThreads).toBe(1));
    await useWorkspace.getState().refreshThreads("a");
    resolve([thread("old", "a"), thread("other", "b")]);
    await poll;
    expect(useWorkspace.getState().threadIds.a?.data).toEqual(["new"]);
    expect(useWorkspace.getState().threads.old).toBeUndefined();
    expect(useWorkspace.getState().threadIds.b?.data).toEqual(["other"]);
  });
});
/**
 * Issue #1118's idle poll: one project list, one global thread list, and the approvals only while
 * there is a run they can belong to. Pending approvals are created by a waiting run and expired when
 * it finishes, and an open thread's stream reads one the moment it lands, so an idle app can leave
 * the list alone; the polled threads' `active_run` is what says whether one can exist.
 */
describe("idle approval polling", () => {
  const a = project("a");
  const active = (value: Thread): Thread => ({ ...value, active_run: { id: `run-${value.id}` } as never });

  it("reads one project list and one thread list, and no approvals, with no run to watch", async () => {
    useWorkspace.setState({ projects: ready([a]), threadIds: {}, threads: {}, approvals: ready([]) });
    const server = stubPollingFetch({
      projects: () => [a],
      allThreads: () => [thread("one", "a")],
    });
    await useWorkspace.getState().refreshAll({ quick: true });
    expect(server.counts.projects).toBe(1);
    expect(server.counts.allThreads).toBe(1);
    expect(server.counts.threads).toBe(0);
    expect(server.counts.pendingApprovals).toBe(0);
  });

  it("reads approvals when the thread list fails, since a run elsewhere may be waiting", async () => {
    useWorkspace.setState({ projects: ready([a]), threadIds: {}, threads: {}, approvals: ready([]) });
    const server = stubPollingFetch({
      projects: () => [a],
      allThreads: () => Promise.reject(new Error("unavailable")),
      threads: () => [],
      pendingApprovals: () => [{ id: "ap" } as Approval],
    });
    await useWorkspace.getState().refreshAll({ quick: true });
    expect(server.counts.pendingApprovals).toBe(1);
    expect(useWorkspace.getState().approvals.data?.map((entry) => entry.id)).toEqual(["ap"]);
  });

  it("reads approvals while the project catalog fails, then idles again once it reads", async () => {
    useWorkspace.setState({ projects: ready([a]), threadIds: {}, threads: {}, approvals: ready([]) });
    const server = stubPollingFetch({
      projects: () => Promise.reject(new Error("unavailable")),
      allThreads: () => [thread("one", "a")],
      pendingApprovals: () => [{ id: "ap" } as Approval],
    });
    // The failed read may hide a project added since the last good one, so its waiting run is unseen.
    await useWorkspace.getState().refreshAll({ quick: true });
    expect(useWorkspace.getState().projects.error).not.toBeNull();
    expect(server.counts.pendingApprovals).toBe(1);
    expect(useWorkspace.getState().approvals.data?.map((entry) => entry.id)).toEqual(["ap"]);
    // The catalog reads again and the pending clears, then the idle poll leaves approvals alone.
    server.handlers.projects = () => [a];
    server.handlers.pendingApprovals = () => [];
    await useWorkspace.getState().refreshAll({ quick: true });
    await useWorkspace.getState().refreshAll({ quick: true });
    expect(useWorkspace.getState().projects.error).toBeNull();
    expect(server.counts.pendingApprovals).toBe(2);
  });

  it("keeps one approvals read a poll while a run known from the last poll can wait on one", async () => {
    const one = active(thread("one", "a"));
    useWorkspace.setState({ projects: ready([a]), threadIds: {}, threads: { one }, approvals: ready([]) });
    const server = stubPollingFetch({
      projects: () => [a],
      allThreads: () => [one],
      pendingApprovals: () => [{ id: "ap" } as Approval],
    });
    await useWorkspace.getState().refreshAll({ quick: true });
    expect(server.counts.pendingApprovals).toBe(1);
    expect(useWorkspace.getState().approvals.data?.map((entry) => entry.id)).toEqual(["ap"]);
  });

  it("asks in the same poll that first sees a run that started since the last one", async () => {
    useWorkspace.setState({ projects: ready([a]), threadIds: {}, threads: {}, approvals: ready([]) });
    const server = stubPollingFetch({
      projects: () => [a],
      allThreads: () => [active(thread("one", "a"))],
      pendingApprovals: () => [{ id: "ap" } as Approval],
    });
    await useWorkspace.getState().refreshAll({ quick: true });
    expect(server.counts.pendingApprovals).toBe(1);
    expect(useWorkspace.getState().approvals.data?.map((entry) => entry.id)).toEqual(["ap"]);
  });

  it("keeps reading one pending on screen so it clears when its run ends elsewhere", async () => {
    useWorkspace.setState({ projects: ready([a]), threadIds: {}, threads: {}, approvals: ready([{ id: "ap" } as Approval]) });
    const server = stubPollingFetch({
      projects: () => [a],
      allThreads: () => [thread("one", "a")],
      pendingApprovals: () => [],
    });
    await useWorkspace.getState().refreshAll({ quick: true });
    expect(server.counts.pendingApprovals).toBe(1);
    expect(useWorkspace.getState().approvals.data).toEqual([]);
    // The list is empty and no run is listed now: the next idle poll leaves it alone.
    await useWorkspace.getState().refreshAll({ quick: true });
    expect(server.counts.pendingApprovals).toBe(1);
  });
});
