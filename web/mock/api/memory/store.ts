import type { MemoryEntry } from "../../../src/generated/MemoryEntry.ts";
import type { MemoryList } from "../../../src/generated/MemoryList.ts";
import type { MemoryScope } from "../../../src/generated/MemoryScope.ts";
import { err, type MockResponse } from "../types.ts";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function initialMemories(): MemoryEntry[] {
  return [
    {
      id: "mem-pending-1",
      title: "Use Node 22 for web typecheck and Vitest runs",
      lesson: "Prefix local node, npm, and npx commands with the Node 22 binary path so Vite 8 and Vitest 5 match CI.",
      why: "Older global Node versions reject the package engines constraint and fail native ESM imports.",
      scope: "project",
      project_id: "p-app",
      saved_by: "Chief of Staff",
      status: "pending",
      created_at: "2026-12-23T18:10:00Z",
      updated_at: "2026-12-23T18:10:00Z",
      checked_at: null,
    },
    {
      id: "mem-1",
      title: "Keep design tokens on the scale",
      lesson: "Use CSS variables from tokens.css for colors, spacing, radii, and type sizes instead of literal hex values.",
      why: "The design-system style gates verify contrast, token usage, and radius scale across Light, Dark, and Dim themes.",
      scope: "project",
      project_id: "p-app",
      saved_by: "you",
      status: "approved",
      created_at: "2026-12-20T09:15:00Z",
      updated_at: "2026-12-22T14:30:00Z",
      checked_at: "2026-12-22T14:30:00Z",
    },
    {
      id: "mem-2",
      title: "Run architecture and structure checks before opening a PR",
      lesson: "Run structure_audit.py, check_rust_arch.py, and web/scripts/arch-check.mjs after refactoring files.",
      why: "Keeps source files under the 600-line cap and prevents cross-feature import cycles.",
      scope: "project",
      project_id: "p-app",
      saved_by: "you",
      status: "approved",
      created_at: "2026-12-18T11:40:00Z",
      updated_at: "2026-12-21T16:05:00Z",
      checked_at: "2026-12-21T16:05:00Z",
    },
    {
      id: "mem-3",
      title: "Keep PR titles short and conventional",
      lesson: "Use type(scope): summary under 72 characters with plain language and no tool attribution.",
      why: "Matches repository commit hygiene and lets reviewers scan history quickly.",
      scope: "personal",
      project_id: null,
      saved_by: "you",
      status: "approved",
      created_at: "2026-12-15T08:00:00Z",
      updated_at: "2026-12-15T08:00:00Z",
      checked_at: "2026-12-15T08:00:00Z",
    },
  ];
}

function isScope(value: unknown): value is MemoryScope {
  return value === "project" || value === "personal";
}

/** Deterministic in-memory mock for `/api/memory` CRUD, approval, forget, and restore routes. */
export function createMemoryMock() {
  let entries: MemoryEntry[] = initialMemories();
  let forgotten = new Map<string, MemoryEntry>();
  let seq = 0;

  const stamp = () => new Date(Date.UTC(2026, 11, 24, 9, 0, ++seq)).toISOString();

  function reset(): void {
    entries = initialMemories();
    forgotten = new Map();
    seq = 0;
  }

  function list(query: URLSearchParams): MemoryList {
    const scope = query.get("scope");
    const projectId = query.get("project_id");
    const savedBy = query.get("saved_by");
    const needle = (query.get("q") ?? "").trim().toLowerCase();

    const matched = entries.filter((entry) => {
      if (scope && isScope(scope) && entry.scope !== scope) return false;
      if (projectId && entry.project_id !== projectId) return false;
      if (savedBy && entry.saved_by !== savedBy) return false;
      if (needle) {
        const hay = `${entry.title} ${entry.lesson} ${entry.why}`.toLowerCase();
        if (!hay.includes(needle)) return false;
      }
      return true;
    });

    return {
      entries: structuredClone(matched),
      pending_count: entries.filter((entry) => entry.status === "pending").length,
      total_count: entries.length,
      mcp_running: true,
    };
  }

  function handle(method: string, path: string, query: URLSearchParams, body: unknown): MockResponse | null {
    const seg = path.split("/").filter(Boolean).map(decodeURIComponent);
    if (seg[0] !== "api" || seg[1] !== "memory") return null;

    if (seg.length === 2) {
      if (method === "GET") return { status: 200, body: list(query) };
      if (method === "POST") {
        if (!isRecord(body)) return err(400, "invalid_input", "Expected a memory object.");
        const title = typeof body.title === "string" ? body.title.trim() : "";
        const lesson = typeof body.lesson === "string" ? body.lesson.trim() : "";
        const why = typeof body.why === "string" ? body.why.trim() : "";
        const scope = isScope(body.scope) ? body.scope : null;
        if (!title) return err(400, "invalid_input", "Give this memory a short title.");
        if (!lesson) return err(400, "invalid_input", "Write the lesson to remember.");
        if (!scope) return err(400, "invalid_input", "Scope must be project or personal.");
        const projectId = scope === "project" && typeof body.project_id === "string" && body.project_id.trim()
          ? body.project_id.trim()
          : null;
        if (scope === "project" && !projectId) {
          return err(400, "invalid_input", "Project scope requires a project_id.");
        }
        const now = stamp();
        const created: MemoryEntry = {
          id: `mem-custom-${seq}`,
          title,
          lesson,
          why,
          scope,
          project_id: projectId,
          saved_by: typeof body.saved_by === "string" && body.saved_by.trim() ? body.saved_by.trim() : "you",
          status: "approved",
          created_at: now,
          updated_at: now,
          checked_at: now,
        };
        entries = [created, ...entries];
        return { status: 201, body: structuredClone(created) };
      }
      return null;
    }

    const id = seg[2];
    if (!id) return null;

    if (seg.length === 3) {
      const idx = entries.findIndex((entry) => entry.id === id);
      if (idx === -1) return err(404, "not_found", "Memory not found.");
      if (method === "GET") return { status: 200, body: structuredClone(entries[idx]) };
      if (method === "PATCH") {
        if (!isRecord(body)) return err(400, "invalid_input", "Expected a memory patch.");
        const prev = entries[idx]!;
        const title = typeof body.title === "string" ? body.title.trim() : prev.title;
        const lesson = typeof body.lesson === "string" ? body.lesson.trim() : prev.lesson;
        const why = typeof body.why === "string" ? body.why.trim() : body.why === null ? "" : prev.why;
        if (!title) return err(400, "invalid_input", "Give this memory a short title.");
        if (!lesson) return err(400, "invalid_input", "Write the lesson to remember.");
        const updated: MemoryEntry = { ...prev, title, lesson, why, updated_at: stamp() };
        entries = entries.map((entry, at) => (at === idx ? updated : entry));
        return { status: 200, body: structuredClone(updated) };
      }
      if (method === "DELETE") {
        const [removed] = entries.splice(idx, 1);
        if (removed) forgotten.set(removed.id, removed);
        return { status: 204 };
      }
      return null;
    }

    if (seg.length === 4 && method === "POST" && seg[3] === "approve") {
      const idx = entries.findIndex((entry) => entry.id === id);
      if (idx === -1) return err(404, "not_found", "Memory not found.");
      const now = stamp();
      const approved: MemoryEntry = { ...entries[idx]!, status: "approved", updated_at: now, checked_at: now };
      entries = entries.map((entry, at) => (at === idx ? approved : entry));
      return { status: 200, body: structuredClone(approved) };
    }

    if (seg.length === 4 && method === "POST" && seg[3] === "restore") {
      const removed = forgotten.get(id);
      if (!removed) return err(404, "not_found", "Memory not found.");
      forgotten.delete(id);
      const restored: MemoryEntry = { ...removed, updated_at: stamp() };
      entries = [restored, ...entries];
      return { status: 200, body: structuredClone(restored) };
    }

    return null;
  }

  return { reset, handle };
}
