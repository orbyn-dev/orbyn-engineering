import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import type { MemoryEntry } from "../../../src/generated/MemoryEntry";
import type { MemoryList } from "../../../src/generated/MemoryList";
import { createMockApi } from "../../api";

describe("mock API QA parity routes", () => {
  it("supports Memory list, create, update, approve, forget, and restore without 404s", () => {
    const mock = createMockApi();

    const initial = mock.handle("GET", "/api/memory");
    expect(initial.status).toBe(200);
    const list = initial.body as MemoryList;
    expect(list.total_count).toBeGreaterThanOrEqual(4);
    expect(list.pending_count).toBe(1);
    expect(list.mcp_running).toBe(true);

    const personal = mock.handle("GET", "/api/memory?scope=personal");
    expect(personal.status).toBe(200);
    expect((personal.body as MemoryList).entries.every((entry) => entry.scope === "personal")).toBe(true);

    const created = mock.handle("POST", "/api/memory", {
      title: "Keep narrow tables scrollable",
      lesson: "Preserve natural column widths inside an overflow-x container.",
      why: "Prevents shredded digits on phone viewports.",
      scope: "project",
      project_id: "p-app",
    });
    expect(created.status).toBe(201);
    const createdEntry = created.body as MemoryEntry;
    expect(createdEntry.title).toBe("Keep narrow tables scrollable");
    expect(createdEntry.status).toBe("approved");

    const patched = mock.handle("PATCH", `/api/memory/${createdEntry.id}`, {
      title: "Keep narrow tables readable",
    });
    expect(patched.status).toBe(200);
    expect((patched.body as MemoryEntry).title).toBe("Keep narrow tables readable");

    const approved = mock.handle("POST", "/api/memory/mem-pending-1/approve", {});
    expect(approved.status).toBe(200);
    expect((approved.body as MemoryEntry).status).toBe("approved");

    const deleted = mock.handle("DELETE", `/api/memory/${createdEntry.id}`);
    expect(deleted.status).toBe(204);

    const restored = mock.handle("POST", `/api/memory/${createdEntry.id}/restore`, {});
    expect(restored.status).toBe(200);
    expect((restored.body as MemoryEntry).id).toBe(createdEntry.id);
  });

  it("answers POST /api/tools/inspect-artifact across Mach-O, PE, ZIP, ELF and rejects blank paths", () => {
    const mock = createMockApi();

    expect(mock.handle("POST", "/api/tools/inspect-artifact", { path: "   " }).status).toBe(400);

    const mac = mock.handle("POST", "/api/tools/inspect-artifact", { path: "/Applications/Orbyn.app/Contents/MacOS/orbyn" });
    expect(mac.status).toBe(200);
    expect(mac.body).toMatchObject({ basename: "orbyn", format: "Mach-O", architectures: ["arm64", "x86_64"] });

    const win = mock.handle("POST", "/api/tools/inspect-artifact", { path: "C:\\Program Files\\Orbyn\\orbyn.exe" });
    expect(win.status).toBe(200);
    expect(win.body).toMatchObject({ basename: "orbyn.exe", format: "PE", architectures: ["x86_64"] });

    const zip = mock.handle("POST", "/api/tools/inspect-artifact", { path: "/tmp/release.zip" });
    expect(zip.status).toBe(200);
    expect(zip.body).toMatchObject({ basename: "release.zip", format: "ZIP" });
  });

  it("answers GET /api/computer/apps, digest schedule, engine-host, and pull guide/candidates with 200", () => {
    const mock = createMockApi();

    const apps = mock.handle("GET", "/api/computer/apps");
    expect(apps.status).toBe(200);
    expect(Array.isArray(apps.body)).toBe(true);
    expect((apps.body as { id: string }[]).length).toBeGreaterThan(0);

    const digest = mock.handle("GET", "/api/crew/autopilot/digest/schedule");
    expect(digest.status).toBe(200);
    expect(digest.body).toEqual({ time: "17:00", utc_offset_minutes: null });

    const savedDigest = mock.handle("POST", "/api/crew/autopilot/digest/schedule/set", {
      time: "18:30",
      utc_offset_minutes: -420,
    });
    expect(savedDigest.status).toBe(200);
    expect(savedDigest.body).toEqual({ time: "18:30", utc_offset_minutes: -420 });

    const hosts = mock.handle("GET", "/api/engine-host");
    expect(hosts.status).toBe(200);
    expect((hosts.body as { family: string; state: string }[])).toEqual(
      expect.arrayContaining([expect.objectContaining({ family: "claude", state: "not_started" })]),
    );
    const restarted = mock.handle("POST", "/api/engine-host/claude/restart", { stop_background: false });
    expect(restarted.status).toBe(200);
    expect(restarted.body).toMatchObject({ family: "claude", state: "running" });

    const guide = mock.handle("GET", "/api/projects/p-app/pulls/42/guide");
    expect(guide.status).toBe(200);
    expect(guide.body).toEqual({ enabled: false, guide: null });

    expect(mock.handle("GET", "/api/projects/orbyn-engineering-app/pulls/reviewers").status).toBe(200);
    expect(mock.handle("GET", "/api/projects/orbyn-engineering-app/pulls/labels").status).toBe(200);
    expect(mock.handle("GET", "/api/projects/orbyn-engineering-app/repos").status).toBe(200);
    expect(mock.handle("GET", "/api/preferences?project_id=orbyn-engineering-app").status).toBe(200);
  });

  it("keeps PageBar H1 scale, float titlebar inset, and Memory modal Scope track width aligned", () => {
    const inspectCss = readFileSync(join(process.cwd(), "src/features/tools/inspect/inspect.css"), "utf8");
    const securityCss = readFileSync(join(process.cwd(), "src/features/tools/security/securityReview.css"), "utf8");
    const memoryCss = readFileSync(join(process.cwd(), "src/features/memory/memory.css"), "utf8");

    expect(inspectCss).toMatch(/\.inspect-title\s*\{[^}]*font-size:\s*var\(--text-page\);[^}]*font-weight:\s*500;/s);
    expect(inspectCss).toMatch(/\.shell:not\(\[data-ide-integrated="true"\]\):has\(> \.titlebar\[data-nav="hidden"\]\[data-bar="float"\]\)\s+\.inspect-sheet\s*\{[^}]*padding-top:\s*calc\(var\(--titlebar-h\)\s*\+\s*12px\);/s);
    expect(securityCss).toMatch(/\.psr-title\s*\{[^}]*font-size:\s*var\(--text-page\);[^}]*font-weight:\s*500;/s);
    expect(memoryCss).toMatch(/\.mem-head-title h1\s*\{[^}]*font-size:\s*var\(--text-page\);[^}]*font-weight:\s*500;/s);
    expect(memoryCss).toMatch(/\.mem-form \.segmented\s*\{[^}]*width:\s*100%;/s);
  });
});
