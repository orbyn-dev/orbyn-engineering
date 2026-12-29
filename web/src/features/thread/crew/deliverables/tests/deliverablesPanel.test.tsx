import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../../api/types";
import type { SessionTask } from "../../../../../generated/SessionTask";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { useConnection } from "../../../../../product/state/connection";
import { useThreadLogs } from "../../../../../product/state/threadLogs";
import { useUi } from "../../../../../product/state/ui";
import { SessionPanel } from "../../session/SessionPanel";

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

function sampleView(over: Partial<ThreadSessionView> = {}): ThreadSessionView {
  return {
    thread_id: "lead", project_id: "p1", generated_at: ago(0),
    environment: { project_name: "Atlas", trusted: true, branch: "main", baseline_head: "e421c7abcdef" },
    workers: [], shared_tasks: [], background_jobs: [], notices: [], questions: [], deliverables: [],
    ...over,
  };
}

const task = (over: Partial<SessionTask> = {}): SessionTask => ({
  id: "T1", title: "Shared controls", kind: "work", state: "in_progress", depends_on: [], blocked_by: [],
  owner_bot_id: "U2", owner_bot_name: "U2", verification: "pending", attempts: [], ...over,
});

const thread = (): Thread => ({
  id: "lead", project_id: "p1", title: "Remember notifications", engine: "claude", model: "sonnet-4-6",
  cwd: "/repo", worktree: null, skill_profile: null, scratch: false,
  created_at: ago(60), updated_at: ago(1), active_run: null, last_run_state: null,
});

let requests: Array<{ url: string; method: string; body?: unknown }>;

function installFetch(handler?: (url: string, method: string, body?: unknown) => Promise<Response> | Response | null) {
  requests = [];
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
    requests.push({ url: input, method, body });
    const handled = handler?.(input, method, body);
    if (handled) return handled;
    if (input === "/api/crew/threads/lead/session") return new Response(JSON.stringify(sampleView()), { status: 200 });
    if (method === "GET" && /^\/api\/threads\/[^/]+\/diff(?:\?.*)?$/.test(input)) return new Response(JSON.stringify([]), { status: 200 });
    return new Response(JSON.stringify({ code: "not_found", message: "Not found" }), { status: 404 });
  }));
}

beforeEach(() => {
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
  useUi.setState({ panelOpen: true, panelTab: null });
  useThreadLogs.setState({ logs: {} });
  installFetch();
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const panel = () => render(<SessionPanel thread={thread()} goal={null} />);

describe("Deliverables in the session panel", () => {
  it("removes a delivered file, refreshes the view, and surfaces the service's refusal without hiding the row", async () => {
    const base = sampleView();
    const left = {
      path: "src/a.ts", task_id: "T1", attempt_id: "a2", producing_bot_id: "U2", producing_bot_name: "U2 · Builder",
      revision: "e421c7abcdef", digest: "a".repeat(64), size: 100 as unknown as bigint, state: "verified", evidence: "keyboard check",
      selected_by: "person", selected_at: ago(5), last_seen_at: null,
    };
    const right = {
      path: "docs/b.md", task_id: "T1", attempt_id: "a2", producing_bot_id: "U2", producing_bot_name: "U2 · Builder",
      revision: "e421c7abcdef", digest: "b".repeat(64), size: 200 as unknown as bigint, state: "changed",
      current_digest: "c".repeat(64), current_size: 220 as unknown as bigint, selected_by: "person", selected_at: ago(4), last_seen_at: null,
    };
    let current: ThreadSessionView = { ...base, deliverables: [left, right] };
    let refuseRemove = false;
    installFetch((url, method, body) => {
      if (url === "/api/crew/threads/lead/session" && method === "GET") return new Response(JSON.stringify(current), { status: 200 });
      if (url === "/api/crew/threads/lead/session/deliverables/remove" && method === "POST") {
        if (refuseRemove) {
          return new Response(JSON.stringify({ code: "invalid_input", message: "That path is not a presented deliverable." }), { status: 400 });
        }
        const path = (body as { path?: string } | undefined)?.path;
        current = { ...current, deliverables: (current.deliverables ?? []).filter((entry) => entry.path !== path) };
        return new Response("null", { status: 200, headers: { "content-type": "application/json" } });
      }
      return null;
    });
    const user = userEvent.setup();
    panel();
    const section = await screen.findByRole("region", { name: "Deliverables" });
    await user.click(within(section).getByRole("button", { name: "Remove deliverable src/a.ts" }));
    await waitFor(() => expect(requests.some((request) => request.method === "POST" && request.url === "/api/crew/threads/lead/session/deliverables/remove" && JSON.stringify(request.body) === JSON.stringify({ path: "src/a.ts" }))).toBe(true));
    await waitFor(() => expect(within(section).queryByText("src/a.ts")).toBeNull());
    expect(within(section).getByText("docs/b.md")).toBeInTheDocument();

    refuseRemove = true;
    await user.click(within(section).getByRole("button", { name: "Remove deliverable docs/b.md" }));
    expect(await within(section).findByRole("alert")).toHaveTextContent("Couldn't remove docs/b.md · That path is not a presented deliverable.");
    // The row is still there; nothing is hidden or optimistically removed.
    expect(within(section).getByText("docs/b.md")).toBeInTheDocument();
    expect(within(section).getByText("Changed")).toBeInTheDocument();
  });

  it("shows truthful empty and unavailable deliverables states with the guarantee only when known", async () => {
    // A Team thread (one shared task) so the Team Session sections, including Deliverables, are drawn.
    const base = sampleView({ shared_tasks: [task()] });
    let current: ThreadSessionView = { ...base, deliverables: [] };
    installFetch((url, method) => {
      if (url === "/api/crew/threads/lead/session" && method === "GET") return new Response(JSON.stringify(current), { status: 200 });
      return null;
    });
    installFetch((url, method) => {
      if (url === "/api/crew/threads/lead/session" && method === "GET") return new Response(JSON.stringify(current), { status: 200 });
      return null;
    });
    const view = panel();
    const section = await screen.findByRole("region", { name: "Deliverables" });
    expect(section).toHaveTextContent("Selected output files");
    expect(within(section).queryByRole("list", { name: "Deliverables" })).toBeNull();
    view.unmount();

    const { deliverables: _omitted, ...legacy } = base;
    current = legacy as ThreadSessionView;
    panel();
    const legacySection = await screen.findByRole("region", { name: "Deliverables" });
    expect(legacySection).toHaveTextContent("Unavailable.");
    expect(legacySection).toHaveTextContent("Deliverables were not reported by this service version.");
    expect(within(legacySection).queryByRole("list", { name: "Deliverables" })).toBeNull();
  });

  it("presents an observed changed file from task detail with the task id, shows the reported state, then removes it", async () => {
    const base = sampleView();
    const taskOne = task({
      id: "T1", title: "Shared controls", state: "in_progress", owner_bot_id: "U2", owner_bot_name: "U2", verification: "pending",
      brief: "Focus the dialog when it opens.", write_scope: ["src/scope.ts", "src/glob/**"],
      acceptance_checks: [], candidate_revision: "e421c7abcdef",
      attempts: [{ task_id: "a2", bot_id: "U2", bot_name: "U2", state: "running", started_at: ago(1), worker_thread_id: "w2", superseded: false, writer_head: "e421c7abcdef" }],
    });
    const presentedDeliverable = {
      path: "src/controls.ts", task_id: "T1", attempt_id: "a2", producing_bot_id: "U2", producing_bot_name: "U2 · Builder",
      revision: "e421c7abcdef", digest: "a".repeat(64), size: 300 as unknown as bigint, state: "verified", evidence: "keyboard check",
      selected_by: "person", selected_at: ago(1), last_seen_at: null,
    };
    let presented = false;
    const makeView = (): ThreadSessionView => ({
      ...base,
      shared_tasks: [taskOne],
      deliverables: presented ? [presentedDeliverable] : [],
    });
    const diffFiles = [
      { path: "src/controls.ts", status: "modified", additions: 12, deletions: 3, patch: "" },
      { path: "docs/notes.md", status: "added", additions: 5, deletions: 0, patch: "" },
      { path: "src/old.ts", status: "deleted", additions: 0, deletions: 9, patch: "" },
    ];
    installFetch((url, method, body) => {
      if (url === "/api/crew/threads/lead/session" && method === "GET") return new Response(JSON.stringify(makeView()), { status: 200 });
      if (url === "/api/threads/w2/diff" && method === "GET") return new Response(JSON.stringify(diffFiles), { status: 200 });
      if (url === "/api/crew/threads/lead/session/deliverables" && method === "POST") {
        expect(body).toEqual({ task_id: "T1", path: "src/controls.ts" });
        presented = true;
        return new Response(JSON.stringify(presentedDeliverable), { status: 200 });
      }
      if (url === "/api/crew/threads/lead/session/deliverables/remove" && method === "POST") {
        expect(body).toEqual({ path: "src/controls.ts" });
        presented = false;
        return new Response("null", { status: 200, headers: { "content-type": "application/json" } });
      }
      return null;
    });
    const user = userEvent.setup();
    panel();
    await user.click(await screen.findByRole("button", { name: /^Shared controls · In progress/ }));
    const detail = await screen.findByLabelText("Shared task Shared controls");
    expect(await within(detail).findByText("Observed changed files")).toBeInTheDocument();
    expect(await within(detail).findByText("src/controls.ts")).toBeInTheDocument();
    expect(within(detail).getByText("Modified · +12 −3")).toBeInTheDocument();
    expect(within(detail).getByText("docs/notes.md")).toBeInTheDocument();
    expect(within(detail).getByText("Added · +5 −0")).toBeInTheDocument();
    // Deleted paths are not presentable and are never listed; globs in the write scope are not files.
    expect(within(detail).queryByText("src/old.ts")).toBeNull();
    expect(within(detail).queryByText("src/glob/**")).toBeNull();
    expect(within(detail).getByText("src/scope.ts")).toBeInTheDocument();
    expect(within(detail).getByText("Declared for this task; not listed as an observed change.")).toBeInTheDocument();

    await user.click(within(detail).getByRole("button", { name: "Present src/controls.ts" }));
    await waitFor(() => expect(requests.some((request) => request.method === "POST" && request.url === "/api/crew/threads/lead/session/deliverables")).toBe(true));
    expect(await within(detail).findByText("Presented · Verified")).toBeInTheDocument();
    expect(within(detail).getByRole("button", { name: "Remove deliverable src/controls.ts" })).toBeInTheDocument();

    await user.click(within(detail).getByRole("button", { name: "Remove deliverable src/controls.ts" }));
    expect(await within(detail).findByRole("button", { name: "Present src/controls.ts" })).toBeInTheDocument();
    // The delivered row is gone from the section too once the refreshed view reports an empty list.
    await waitFor(() => expect(within(screen.getByRole("region", { name: "Deliverables" })).queryByText("src/controls.ts")).toBeNull());
  });

  it("surfaces a diff failure on task detail and a present refusal with the service message, keeping write-scope files presentable", async () => {
    const base = sampleView();
    const taskOne = task({
      id: "T1", title: "Shared controls", state: "in_progress", owner_bot_id: "U2", owner_bot_name: "U2", verification: "pending",
      write_scope: ["src/scope.ts"], acceptance_checks: [],
      attempts: [{ task_id: "a2", bot_id: "U2", bot_name: "U2", state: "running", started_at: ago(1), worker_thread_id: "w2", superseded: false, writer_head: "e421c7abcdef" }],
    });
    installFetch((url, method) => {
      if (url === "/api/crew/threads/lead/session" && method === "GET") return new Response(JSON.stringify({ ...base, shared_tasks: [taskOne], deliverables: [] }), { status: 200 });
      if (url === "/api/threads/w2/diff" && method === "GET") {
        return new Response(JSON.stringify({ code: "diff_failed", message: "The checkout could not be read." }), { status: 500 });
      }
      if (url === "/api/crew/threads/lead/session/deliverables" && method === "POST") {
        return new Response(JSON.stringify({ code: "invalid_input", message: "Present only an observed changed file or a file inside the task's write scope." }), { status: 400 });
      }
      return null;
    });
    const user = userEvent.setup();
    panel();
    await user.click(await screen.findByRole("button", { name: /^Shared controls · In progress/ }));
    const detail = await screen.findByLabelText("Shared task Shared controls");
    expect(await within(detail).findByText(/Changed files unavailable · The checkout could not be read/)).toBeInTheDocument();
    expect(within(detail).getAllByText("src/scope.ts").length).toBeGreaterThan(0);
    expect(within(detail).getByText("Declared for this task; not listed as an observed change.")).toBeInTheDocument();
    await user.click(within(detail).getByRole("button", { name: "Present src/scope.ts" }));
    const alerts = await within(detail).findAllByRole("alert");
    expect(alerts.map((alert) => alert.textContent).join(" ")).toContain("Couldn't present src/scope.ts · Present only an observed changed file or a file inside the task's write scope.");
    // No optimistic presented state: the row keeps its Present affordance.
    expect(within(detail).getByRole("button", { name: "Present src/scope.ts" })).toBeInTheDocument();
    expect(within(detail).queryByText(/Presented/)).toBeNull();
  });

  it("lists all five deliverable states with bot faces, revisions, evidence labels and the guarantee", async () => {
    const deliverables = [
        {
          path: "src/features/settings/controls/keyboard.ts", task_id: "T1", attempt_id: "a2",
          producing_bot_id: "U2", producing_bot_name: "U2 · Builder", revision: "e421c7abcdef",
          digest: "a".repeat(64), size: 1840 as unknown as bigint, state: "verified", evidence: "keyboard check",
          selected_by: "person", selected_at: ago(12), last_seen_at: null,
        },
        {
          path: "docs/shared-controls.md", task_id: "T1", attempt_id: "a2",
          producing_bot_id: "design", producing_bot_name: "U1 · Designer", revision: "e421c7abcdef",
          digest: "b".repeat(64), size: 920 as unknown as bigint, state: "changed",
          current_digest: "c".repeat(64), current_size: 1010 as unknown as bigint,
          selected_by: "person", selected_at: ago(11), last_seen_at: null,
        },
        {
          path: "fixtures/keyboard/missing.json", task_id: "T2", attempt_id: "a3",
          producing_bot_id: "U3", producing_bot_name: "U3 · Reviewer", revision: "e421c7abcdef",
          digest: "d".repeat(64), size: 320 as unknown as bigint, state: "missing",
          selected_by: "person", selected_at: ago(10), last_seen_at: ago(5),
        },
        {
          path: "docs/moved-guide.md", task_id: "T1", attempt_id: "a2",
          producing_bot_id: "U2", producing_bot_name: "U2 · Builder", revision: "e421c7abcdef",
          digest: "e".repeat(64), size: 640 as unknown as bigint, state: "moved", moved_to: "docs/guides/keyboard.md",
          selected_by: "person", selected_at: ago(9), last_seen_at: ago(4),
        },
        {
          path: "src/features/settings/controls/narrow.ts", task_id: "T1", attempt_id: "a2",
          producing_bot_id: "chief", producing_bot_name: "Chief of Staff", revision: "e421c7abcdef",
          digest: "f".repeat(64), size: 420 as unknown as bigint, state: "presented", evidence: null,
          selected_by: "chief", selected_at: ago(3), last_seen_at: null,
        },
        {
          path: "docs/future.md", task_id: "T1", attempt_id: "a2",
          producing_bot_id: "U2", producing_bot_name: "U2 · Builder", revision: "e421c7abcdef",
          digest: "0".repeat(64), size: 100 as unknown as bigint, state: "future_state",
          selected_by: "person", selected_at: ago(2), last_seen_at: null,
        },
      ];
    installFetch((url, method) => (method === "GET" && url === "/api/crew/threads/lead/session"
      ? new Response(JSON.stringify(sampleView({ deliverables })), { status: 200 })
      : null));
    panel();
    const section = await screen.findByRole("region", { name: "Deliverables" });
    // Selected final files only, with bot face/name, revision, state pill, evidence and the guarantee.
    expect(section).toHaveTextContent("6 · 1 verified · 1 presented · 1 changed · 1 missing · 1 moved");
    expect(section).toHaveTextContent("src/features/settings/controls/keyboard.ts");
    expect(section).toHaveTextContent("U2 · Builder");
    expect(section).toHaveTextContent("revision e421c7a");
    expect(section).toHaveTextContent("Verified");
    expect(section).toHaveTextContent("Verified by keyboard check for revision e421c7a.");
    expect(section).toHaveTextContent("a".repeat(64).slice(0, 8) + "…" + "a".repeat(64).slice(-4));
    expect(section).toHaveTextContent("1,840 bytes");
    expect(section).toHaveTextContent("Selected by person");
    expect(section).toHaveTextContent("docs/shared-controls.md");
    expect(section).toHaveTextContent("U1 · Designer");
    expect(section).toHaveTextContent("Changed");
    expect(section).toHaveTextContent("Changed since presentation");
    expect(section).toHaveTextContent("1,010 bytes");
    expect(section).toHaveTextContent("fixtures/keyboard/missing.json");
    expect(section).toHaveTextContent("Missing");
    expect(section).toHaveTextContent("Missing · last seen");
    expect(section).toHaveTextContent("docs/moved-guide.md");
    expect(section).toHaveTextContent("Moved");
    expect(section).toHaveTextContent("Moved to docs/guides/keyboard.md");
    expect(section).toHaveTextContent("src/features/settings/controls/narrow.ts");
    expect(section).toHaveTextContent("Presented by Chief");
    expect(section).toHaveTextContent("State not reported");
    expect(section.querySelectorAll(".crew-dl-row")).toHaveLength(6);
    expect(within(section).getAllByRole("button", { name: /Remove deliverable / })).toHaveLength(6);
    expect(within(section).getByRole("button", { name: "Remove deliverable docs/shared-controls.md" })).toBeInTheDocument();
    // Bot faces render in the list without inventing names: every row has one.
    expect(section.querySelectorAll(".bf-root")).toHaveLength(6);
  });

  it("moves focus to the next deliverable Remove button when a focused deliverable is removed", async () => {
    let rows = [
      { path: "a.ts", task_id: "T1", attempt_id: "a1", producing_bot_id: "U2", producing_bot_name: "U2", revision: "e421c7abcdef", digest: "a".repeat(64), size: 10 as unknown as bigint, state: "verified", evidence: null, selected_by: "person", selected_at: ago(2), last_seen_at: null },
      { path: "b.ts", task_id: "T1", attempt_id: "a1", producing_bot_id: "U2", producing_bot_name: "U2", revision: "e421c7abcdef", digest: "b".repeat(64), size: 10 as unknown as bigint, state: "verified", evidence: null, selected_by: "person", selected_at: ago(1), last_seen_at: null },
    ];
    installFetch((url, method) => {
      if (method === "GET" && url === "/api/crew/threads/lead/session") return new Response(JSON.stringify(sampleView({ deliverables: rows })), { status: 200 });
      if (method === "POST" && url === "/api/crew/threads/lead/session/deliverables/remove") { rows = rows.slice(1); return new Response("null", { status: 200, headers: { "content-type": "application/json" } }); }
      return null;
    });
    const user = userEvent.setup();
    panel();
    const removeA = await screen.findByRole("button", { name: "Remove deliverable a.ts" });
    removeA.focus();
    await user.click(removeA);
    await waitFor(() => expect(screen.getByRole("button", { name: "Remove deliverable b.ts" })).toHaveFocus());
  });
});
