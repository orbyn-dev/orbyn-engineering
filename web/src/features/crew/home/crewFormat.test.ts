// @vitest-environment node
import { describe, expect, it } from "vitest";
import {
  PLAIN_STATUS,
  botStateForPlainStatus,
  friendlyBotName,
  friendlyTaskTitle,
  formatScrubbedError,
  inferCanonicalBotRole,
  looksLikeInternalId,
} from "./crewFormat";

describe("crewFormat", () => {
  describe("PLAIN_STATUS & botStateForPlainStatus", () => {
    it("maps plain status keys to labels and BotState", () => {
      expect(PLAIN_STATUS.working).toEqual({ key: "working", label: "Working" });
      expect(PLAIN_STATUS.waiting).toEqual({ key: "waiting", label: "Waiting on you" });
      expect(PLAIN_STATUS.done).toEqual({ key: "done", label: "Done" });
      expect(PLAIN_STATUS.failed).toEqual({ key: "failed", label: "Failed" });

      expect(botStateForPlainStatus("working")).toBe("working");
      expect(botStateForPlainStatus("waiting")).toBe("waiting");
      expect(botStateForPlainStatus("done")).toBe("idle");
      expect(botStateForPlainStatus("failed")).toBe("failed");
    });
  });

  describe("looksLikeInternalId", () => {
    it("identifies blank strings, hashes, prefixed IDs, UUIDs, ULIDs, and alphanumeric IDs", () => {
      expect(looksLikeInternalId(null)).toBe(true);
      expect(looksLikeInternalId(undefined)).toBe(true);
      expect(looksLikeInternalId("")).toBe(true);
      expect(looksLikeInternalId("   ")).toBe(true);
      expect(looksLikeInternalId("sha256:9f86d081884c7d659a2feaa0c55ad015")).toBe(true);
      expect(looksLikeInternalId("a".repeat(40))).toBe(true);
      expect(looksLikeInternalId("0123456789abcdef".repeat(4))).toBe(true);
      expect(looksLikeInternalId("worker-3cda9f10")).toBe(true);
      expect(looksLikeInternalId("WORKER-A369C52F")).toBe(true);
      expect(looksLikeInternalId("crew-redirec")).toBe(true);
      expect(looksLikeInternalId("task_12ab")).toBe(true);
      expect(looksLikeInternalId("run-rev-err")).toBe(true);
      expect(looksLikeInternalId("bg-0001")).toBe(true);
      expect(looksLikeInternalId("thread-abcd12")).toBe(true);
      expect(looksLikeInternalId("01m98bg098gk")).toBe(true);
      expect(looksLikeInternalId("01ARZ3NDEKTSV4RRFFQ69G5FAV")).toBe(true);
      expect(looksLikeInternalId("550e8400-e29b-41d4-a716-446655440000")).toBe(true);
    });

    it("never rejects real multi-word titles or plain role names", () => {
      expect(looksLikeInternalId("Tighten the redirect allow-list")).toBe(false);
      expect(looksLikeInternalId("Auth refactor v2")).toBe(false);
      expect(looksLikeInternalId("Builder")).toBe(false);
      expect(looksLikeInternalId("Reviewer")).toBe(false);
      expect(looksLikeInternalId("Chief of Staff")).toBe(false);
      expect(looksLikeInternalId("Security Reviewer")).toBe(false);
      expect(looksLikeInternalId("PR review gate")).toBe(false);
    });
  });

  describe("inferCanonicalBotRole", () => {
    it("infers canonical roles from IDs and labels, falling back cleanly", () => {
      expect(inferCanonicalBotRole("worker-3cda9f10")).toBe("builder");
      expect(inferCanonicalBotRole("review-gate-1")).toBe("reviewer");
      expect(inferCanonicalBotRole("security_lane")).toBe("reviewer");
      expect(inferCanonicalBotRole("qa-runner-2")).toBe("qa");
      expect(inferCanonicalBotRole("designer-01")).toBe("designer");
      expect(inferCanonicalBotRole("research-bot-1")).toBe("researcher");
      expect(inferCanonicalBotRole("chief-of-staff")).toBe("chief_of_staff");
      expect(inferCanonicalBotRole("Lead")).toBe("chief_of_staff");
      expect(inferCanonicalBotRole("crew-redirec", "reviewer")).toBe("reviewer");
      expect(inferCanonicalBotRole("", "builder")).toBe("builder");
      expect(inferCanonicalBotRole("unknown-id")).toBe("custom");
    });
  });

  describe("friendlyBotName", () => {
    it("converts raw worker IDs and canonical roles while preserving readable custom names", () => {
      expect(friendlyBotName("worker-3cda9f10")).toBe("Builder");
      expect(friendlyBotName("worker-a369c52f")).toBe("Builder");
      expect(friendlyBotName("crew-redirec")).toBe("Team bot");
      expect(friendlyBotName("crew-redirec", "reviewer")).toBe("Reviewer");
      expect(friendlyBotName("chief_of_staff")).toBe("Chief of Staff");
      expect(friendlyBotName("designer")).toBe("Designer");
      expect(friendlyBotName("qa")).toBe("QA");
      expect(friendlyBotName("researcher")).toBe("Researcher");
      expect(friendlyBotName("Security Reviewer")).toBe("Security Reviewer");
      expect(friendlyBotName(null, "reviewer")).toBe("Reviewer");
      expect(friendlyBotName(undefined)).toBe("Team bot");
    });
  });

  describe("friendlyTaskTitle", () => {
    it("returns trimmed title when human-readable and fallback when blank or internal ID", () => {
      expect(friendlyTaskTitle("  Tighten the redirect allow-list  ", "Active team run")).toBe(
        "Tighten the redirect allow-list",
      );
      expect(friendlyTaskTitle("01m98bg098gk", "Active team run")).toBe("Active team run");
      expect(friendlyTaskTitle("crew-redirec", "Active team run")).toBe("Active team run");
      expect(friendlyTaskTitle("  ", "Active team run")).toBe("Active team run");
      expect(friendlyTaskTitle(null, "Active team run")).toBe("Active team run");
    });
  });

  describe("formatScrubbedError", () => {
    it("preserves readable errors and scrubs blank, ID-only, or raw hash strings", () => {
      expect(formatScrubbedError(null)).toBeNull();
      expect(formatScrubbedError("   ")).toBeNull();
      expect(formatScrubbedError("worker-3cda9f10")).toBeNull();
      expect(formatScrubbedError("sha256:abcdef0123456789")).toBeNull();
      expect(formatScrubbedError("Reviewer model opus-unknown is not available.")).toBe(
        "Reviewer model opus-unknown is not available.",
      );
      expect(formatScrubbedError("  Line one\n  line two  ")).toBe("Line one line two");
      expect(
        formatScrubbedError(
          `Failed at ${"a".repeat(40)} during build.`,
        ),
      ).toBe("Failed at during build.");
    });
  });
});
