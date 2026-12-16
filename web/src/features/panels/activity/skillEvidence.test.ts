import { describe, expect, it } from "vitest";
import type { JsonValue, WireThreadEvent } from "../../../api/types";
import { skillEvidence, skillReceipts } from "./skillEvidence";

const at = (minute: number, second = 0) => new Date(2026, 11, 16, 10, minute, second).toISOString();
const wire = (seq: number, event: WireThreadEvent["event"]): WireThreadEvent => ({ seq, thread_id: "t1", run_id: "r1", ts: at(30, seq), event } as WireThreadEvent);
const custom = (seq: number, name: string, value: unknown): WireThreadEvent => wire(seq, { type: "CUSTOM", name, value: value as JsonValue });
const sha = (char: string) => char.repeat(64);
const base = {
  skill_id: "how", source: "library", digest: sha("a"), library_revision: "b".repeat(40),
  file: "SKILL.md", original_digest: sha("a"), original_bytes: 2000, delivered_bytes: 2000,
  truncated: false, pinned: true,
};

describe("skill receipt parser", () => {
  it("accepts legacy receipts and extended receipts with a selection basis and purpose", () => {
    expect(skillEvidence(base)).toMatchObject({ id: "how", digest: sha("a") });
    const extended = { ...base, selection_basis: "explicit_profile", purpose: "required by profile" };
    expect(skillEvidence(extended)).toMatchObject({
      id: "how", selectionBasis: "explicit_profile", purpose: "required by profile",
    });
    const redacted = { ...base, selection_basis: "optional_discovery", purpose: "review auth with [redacted]" };
    expect(skillEvidence(redacted)).toMatchObject({
      selectionBasis: "optional_discovery", purpose: "review auth with [redacted]",
    });
  });

  it("accepts all four bases and a bounded one-line purpose", () => {
    for (const selection_basis of ["explicit_profile", "default_allowed", "device_approved", "optional_discovery"]) {
      expect(skillEvidence({ ...base, selection_basis, purpose: "x".repeat(160) })).toMatchObject({ selectionBasis: selection_basis });
    }
  });

  it("rejects an unknown basis, an over-long/control purpose and unknown receipt keys", () => {
    expect(skillEvidence({ ...base, selection_basis: "allowed_default" })).toBeNull();
    expect(skillEvidence({ ...base, selection_basis: "" })).toBeNull();
    expect(skillEvidence({ ...base, purpose: "x".repeat(161) })).toBeNull();
    expect(skillEvidence({ ...base, purpose: "line\nbreak" })).toBeNull();
    expect(skillEvidence({ ...base, purpose: "" })).toBeNull();
    expect(skillEvidence({ ...base, body: "secret body" })).toBeNull();
  });

  it("treats skill.partial as a partial receipt and keeps its basis/purpose", () => {
    const events = [
      wire(1, { type: "RUN_STARTED", threadId: "t1", runId: "r1" }),
      custom(2, "skill.partial", {
        ...base, file: "references/guide.md", digest: sha("e"), original_digest: sha("e"),
        original_bytes: 500, delivered_bytes: 500, selection_basis: "optional_discovery",
        purpose: "read the guide",
      }),
      wire(3, { type: "RUN_FINISHED", threadId: "t1", runId: "r1", outcome: { type: "success" } }),
    ];
    const receipts = skillReceipts(events, "t1").get("r1") ?? [];
    expect(receipts).toHaveLength(1);
    expect(receipts[0]!.skill).toMatchObject({
      partial: true, file: "references/guide.md", selectionBasis: "optional_discovery", purpose: "read the guide",
    });
  });
});
