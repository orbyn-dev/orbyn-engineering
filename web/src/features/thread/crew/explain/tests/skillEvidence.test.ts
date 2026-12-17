import { describe, expect, it } from "vitest";
import type { JsonValue, WireThreadEvent } from "../../../../../api/types";
import { skillEvidenceOf } from "../skillEvidence";

const at = (minute: number, second = 0) => new Date(2026, 11, 16, 10, minute, second).toISOString();
const wire = (seq: number, event: WireThreadEvent["event"]): WireThreadEvent => ({ seq, thread_id: "w2", run_id: "r1", ts: at(30, seq), event } as WireThreadEvent);
const custom = (seq: number, name: string, value: unknown): WireThreadEvent => wire(seq, { type: "CUSTOM", name, value: value as JsonValue });

const sha = (char: string) => char.repeat(64);

function evidence(): WireThreadEvent[] {
  return [
    wire(1, { type: "RUN_STARTED", threadId: "w2", runId: "r1" }),
    custom(2, "skill.loaded", {
      skill_id: "orbyn-ui-design", source: "library", digest: sha("a"), library_revision: "b".repeat(40),
      file: "SKILL.md", original_digest: sha("a"), original_bytes: 2000, delivered_bytes: 2000, truncated: false, pinned: true,
    }),
    custom(3, "skill.loaded", {
      skill_id: "orbyn-ui-design", source: "library", digest: sha("a"), library_revision: "b".repeat(40),
      file: "SKILL.md", original_digest: sha("a"), original_bytes: 2000, delivered_bytes: 2000, truncated: false, pinned: true,
    }),
    custom(4, "skill.loaded", {
      skill_id: "how", source: "device", digest: sha("d"), library_revision: null,
      file: "references/guide.md", original_digest: sha("e"), original_bytes: 10000, delivered_bytes: 1500, truncated: true, pinned: true,
    }),
    custom(5, "skill.unavailable", { skill_id: "how", source: "library", file: "SKILL.md", reason: "revoked", pinned: true }),
    custom(6, "skill.unavailable", { skill_id: "how", source: "library", file: "SKILL.md", reason: "revoked", pinned: true }),
    custom(7, "skill.unavailable", { skill_id: "legacy", source: "device", file: "../secret.md", reason: "something-new", pinned: false }),
    custom(8, "skill.unavailable", { source: "library", reason: "missing" }),
    wire(9, { type: "RUN_FINISHED", threadId: "w2", runId: "r1", outcome: { type: "success" } }),
  ];
}

describe("skill evidence model", () => {
  it("keeps full and partial load receipts distinct, collapses repeats and never shows a capped body as full", () => {
    const model = skillEvidenceOf(evidence(), "w2");
    expect(model.receipts.map((row) => [row.skillId, row.source, row.file, row.partial, row.count])).toEqual([
      ["orbyn-ui-design", "Library", "SKILL.md", false, 2],
      ["how", "Device", "references/guide.md", true, 1],
    ]);
    const full = model.receipts[0]!;
    expect(full).toMatchObject({ deliveredBytes: 2000, originalBytes: 2000, revision: "b".repeat(40) });
    expect(full.digest).toBe("sha256:aaaaaaaa…aaaa");
    const partial = model.receipts[1]!;
    expect(partial).toMatchObject({ partial: true, originalBytes: 10000, deliveredBytes: 1500, originalDigest: "sha256:eeeeeeee…eeee" });
    expect(partial.revision).toBeNull();
  });

  it("lists unavailable pinned skills with known reasons, drops unsafe paths and never echoes an unknown reason", () => {
    const model = skillEvidenceOf(evidence(), "w2");
    expect(model.unavailable.map((row) => [row.skillId, row.source, row.file, row.reason, row.reasonLabel, row.pinned])).toEqual([
      ["how", "Library", "SKILL.md", "revoked", "revoked", true],
      ["legacy", "Device", null, "unknown", "reason not reported", false],
    ]);
  });

  it("returns nothing when no run or receipts loaded, or for another worker's events", () => {
    expect(skillEvidenceOf([], "w2")).toEqual({ receipts: [], unavailable: [] });
    expect(skillEvidenceOf(evidence(), "other")).toEqual({ receipts: [], unavailable: [] });
    const noRun = [custom(2, "skill.loaded", { skill_id: "x", source: "library", digest: sha("a"), library_revision: null, file: "SKILL.md", original_digest: sha("a"), original_bytes: 1, delivered_bytes: 1, truncated: false, pinned: true })];
    expect(skillEvidenceOf(noRun, "w2").receipts).toEqual([]);
  });

  it("exposes selection basis and bounded purpose, and includes skill.partial receipts", () => {
    const events = [
      wire(1, { type: "RUN_STARTED", threadId: "w2", runId: "r1" }),
      custom(2, "skill.loaded", {
        skill_id: "how", source: "library", digest: sha("a"), library_revision: "b".repeat(40),
        file: "SKILL.md", original_digest: sha("a"), original_bytes: 10, delivered_bytes: 10,
        truncated: false, pinned: true, selection_basis: "explicit_profile", purpose: "required by profile",
      }),
      custom(3, "skill.partial", {
        skill_id: "how", source: "library", digest: sha("e"), library_revision: "b".repeat(40),
        file: "references/guide.md", original_digest: sha("e"), original_bytes: 500, delivered_bytes: 500,
        truncated: false, pinned: true, selection_basis: "optional_discovery", purpose: "read the guide",
      }),
      wire(4, { type: "RUN_FINISHED", threadId: "w2", runId: "r1", outcome: { type: "success" } }),
    ];
    const rows = skillEvidenceOf(events, "w2").receipts;
    expect(rows.map((row) => [row.file, row.partial, row.selectionBasis, row.purpose])).toEqual([
      ["SKILL.md", false, "explicit_profile", "required by profile"],
      ["references/guide.md", true, "optional_discovery", "read the guide"],
    ]);
  });
});
