import { useEffect, useState } from "react";
import { ApiFailure } from "../../api/client";
import type { MemoryEntry } from "../../generated/MemoryEntry";
import type { MemoryList } from "../../generated/MemoryList";
import { useUi } from "../../product/state/ui";
import { Toasts } from "../../product/ui/Toasts";
import { MemoryView, type MemoryScopeFilter } from "./MemoryPage";
import { MEMORY_FRAMES, type MemoryFrameId } from "./previews";
import "./memory.css";
import "./preview.css";

const PROJECTS = [
  { id: "proj-orbyn", name: "orbyn-engineering" },
  { id: "proj-docs", name: "orbyn-docs" },
];

const SAMPLE_ENTRIES: MemoryEntry[] = [
  {
    id: "mem-pending-1",
    title: "Run cargo-remote for Linux suites",
    lesson: "Use output/cargo-remote.sh --worktree <wt> instead of running full cargo tests locally on Mac.",
    why: "Keeps the Mac responsive and matches the Linux CI environment.",
    scope: "project",
    project_id: "proj-orbyn",
    saved_by: "claude",
    status: "pending",
    created_at: "2026-12-06T14:20:00Z",
    updated_at: "2026-12-06T14:20:00Z",
    checked_at: null,
  },
  {
    id: "mem-approved-1",
    title: "Use theme tokens in feature CSS",
    lesson: "Keep all colors on CSS custom properties in tokens.css and use muted text tokens for secondary copy.",
    why: "Enforced by tokens.test.ts and tokens.contrast.test.ts.",
    scope: "project",
    project_id: "proj-orbyn",
    saved_by: "user",
    status: "approved",
    created_at: "2026-12-05T10:15:00Z",
    updated_at: "2026-12-05T10:15:00Z",
    checked_at: "2026-12-06T09:00:00Z",
  },
  {
    id: "mem-stale-1",
    title: "Check legacy sidebar nav layout",
    lesson: "Always check SidebarChrome.tsx when adding top-level navigation links.",
    why: "Sidebar tests verify link ordering.",
    scope: "personal",
    project_id: null,
    saved_by: "codex",
    status: "stale",
    created_at: "2026-11-28T08:00:00Z",
    updated_at: "2026-12-01T12:00:00Z",
    checked_at: "2026-12-02T12:00:00Z",
  },
];

const SAMPLE_LIST: MemoryList = {
  entries: SAMPLE_ENTRIES,
  pending_count: 1,
  total_count: 3,
  mcp_running: true,
};

const EMPTY_LIST: MemoryList = {
  entries: [],
  pending_count: 0,
  total_count: 0,
  mcp_running: true,
};

function noopAsync(): Promise<void> {
  return Promise.resolve();
}

function StatesShowcase() {
  const [scope, setScope] = useState<MemoryScopeFilter>("all");
  const noop = () => undefined;
  return (
    <div className="mem-preview-states">
      <section className="mem-preview-block">
        <h2>Loading state</h2>
        <MemoryView
          data={null}
          loading
          error={null}
          offline={false}
          scope={scope}
          search=""
          projects={PROJECTS}
          selectedProjectId="proj-orbyn"
          selectedEntry={null}
          forgettingEntry={null}
          addingOpen={false}
          onScopeChange={setScope}
          onProjectChange={noop}
          onSearchChange={noop}
          onSelectEntry={noop}
          onOpenAdd={noop}
          onRequestForget={noop}
          onRetry={noop}
          onCreate={noopAsync}
          onUpdate={noopAsync}
          onApprove={noopAsync}
          onDiscard={noopAsync}
          onConfirmForget={noopAsync}
        />
      </section>
      <section className="mem-preview-block">
        <h2>Empty state</h2>
        <MemoryView
          data={EMPTY_LIST}
          loading={false}
          error={null}
          offline={false}
          scope="all"
          search=""
          projects={PROJECTS}
          selectedProjectId="proj-orbyn"
          selectedEntry={null}
          forgettingEntry={null}
          addingOpen={false}
          onScopeChange={noop}
          onProjectChange={noop}
          onSearchChange={noop}
          onSelectEntry={noop}
          onOpenAdd={noop}
          onRequestForget={noop}
          onRetry={noop}
          onCreate={noopAsync}
          onUpdate={noopAsync}
          onApprove={noopAsync}
          onDiscard={noopAsync}
          onConfirmForget={noopAsync}
        />
      </section>
      <section className="mem-preview-block">
        <h2>Error state</h2>
        <MemoryView
          data={null}
          loading={false}
          error={new ApiFailure("unavailable", "Could not read local memory store.", 503)}
          offline={false}
          scope="all"
          search=""
          projects={PROJECTS}
          selectedProjectId="proj-orbyn"
          selectedEntry={null}
          forgettingEntry={null}
          addingOpen={false}
          onScopeChange={noop}
          onProjectChange={noop}
          onSearchChange={noop}
          onSelectEntry={noop}
          onOpenAdd={noop}
          onRequestForget={noop}
          onRetry={noop}
          onCreate={noopAsync}
          onUpdate={noopAsync}
          onApprove={noopAsync}
          onDiscard={noopAsync}
          onConfirmForget={noopAsync}
        />
      </section>
      <section className="mem-preview-block">
        <h2>Offline state</h2>
        <MemoryView
          data={SAMPLE_LIST}
          loading={false}
          error={null}
          offline
          scope="all"
          search=""
          projects={PROJECTS}
          selectedProjectId="proj-orbyn"
          selectedEntry={null}
          forgettingEntry={null}
          addingOpen={false}
          onScopeChange={noop}
          onProjectChange={noop}
          onSearchChange={noop}
          onSelectEntry={noop}
          onOpenAdd={noop}
          onRequestForget={noop}
          onRetry={noop}
          onCreate={noopAsync}
          onUpdate={noopAsync}
          onApprove={noopAsync}
          onDiscard={noopAsync}
          onConfirmForget={noopAsync}
        />
      </section>
    </div>
  );
}

/**
 * Dev-only preview frames (`t-memory`, `t-memory-detail`, `t-memory-forget`, `t-memory-states`)
 * rendered purely from static sample data with zero network calls.
 */
export default function MemoryPreview({ frame }: { frame: MemoryFrameId }) {
  const [scope, setScope] = useState<MemoryScopeFilter>("all");
  const [search, setSearch] = useState("");
  const [selected, setSelected] = useState<MemoryEntry | null>(
    frame === "t-memory-detail" ? SAMPLE_ENTRIES[1]! : null,
  );
  const [forgetting, setForgetting] = useState<MemoryEntry | null>(
    frame === "t-memory-forget" ? SAMPLE_ENTRIES[1]! : null,
  );

  useEffect(() => {
    document.title = `Memory preview · ${frame}`;
    setSelected(frame === "t-memory-detail" ? SAMPLE_ENTRIES[1]! : null);
    setForgetting(frame === "t-memory-forget" ? SAMPLE_ENTRIES[1]! : null);
    if (frame === "t-memory-forget") {
      useUi.getState().pushToast(
        "Forgot “Use theme tokens in feature CSS”.",
        "done",
        { label: "Undo", run: () => undefined },
        { durationMs: 10_000 },
      );
    } else {
      useUi.setState({ toasts: [] });
    }
    return () => {
      useUi.setState({ toasts: [] });
    };
  }, [frame]);

  const filteredEntries = SAMPLE_ENTRIES.filter((entry) => {
    if (scope !== "all" && entry.scope !== scope) return false;
    const needle = search.trim().toLowerCase();
    if (!needle) return true;
    return `${entry.title} ${entry.lesson} ${entry.why}`.toLowerCase().includes(needle);
  });

  return (
    <main className="mem-preview-root">
      <nav className="mem-preview-nav" aria-label="Memory preview frames">
        {MEMORY_FRAMES.map((id) => (
          <a
            key={id}
            href={`#/preview/memory/${id}`}
            aria-current={id === frame ? "page" : undefined}
          >
            {id}
          </a>
        ))}
      </nav>
      {frame === "t-memory-states" ? (
        <StatesShowcase />
      ) : (
        <MemoryView
          data={{ ...SAMPLE_LIST, entries: filteredEntries }}
          loading={false}
          error={null}
          offline={false}
          scope={scope}
          search={search}
          projects={PROJECTS}
          selectedProjectId="proj-orbyn"
          selectedEntry={selected}
          forgettingEntry={forgetting}
          addingOpen={false}
          onScopeChange={setScope}
          onProjectChange={() => undefined}
          onSearchChange={setSearch}
          onSelectEntry={setSelected}
          onOpenAdd={() => undefined}
          onRequestForget={setForgetting}
          onRetry={() => undefined}
          onCreate={noopAsync}
          onUpdate={noopAsync}
          onApprove={noopAsync}
          onDiscard={noopAsync}
          onConfirmForget={noopAsync}
        />
      )}
      <Toasts />
    </main>
  );
}
