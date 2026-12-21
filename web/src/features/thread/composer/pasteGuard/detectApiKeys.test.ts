import { describe, expect, it } from "vitest";
import {
  buildResolvedPasteText,
  detectApiKeys,
  maskApiKey,
  scrubSecretFromText,
} from "./detectApiKeys";

// Synthetic test tokens built from non-live test prefixes and zero padding.
const SYNTHETIC_OPENAI = `sk-test-fake-${"0".repeat(20)}1234`;
const SYNTHETIC_ANTHROPIC = `sk-ant-api03-testfake${"0".repeat(16)}9876`;
const SYNTHETIC_GITHUB = `ghp_${"0".repeat(24)}abcd`;
const SYNTHETIC_GITHUB_PAT = `github_pat_${"0".repeat(24)}efgh`;
const SYNTHETIC_GOOGLE = `AIza${"0".repeat(31)}WXYZ`;
const SYNTHETIC_AWS = `AKIA${"0".repeat(12)}7890`;

describe("detectApiKeys", () => {
  it("detects synthetic provider-shaped API keys with accurate masks and line numbers", () => {
    const pasted = [
      "Use these keys for the local test run:",
      SYNTHETIC_OPENAI,
      "and backup:",
      SYNTHETIC_ANTHROPIC,
    ].join("\n");

    const found = detectApiKeys(pasted);
    expect(found).toHaveLength(2);
    expect(found[0]).toMatchObject({
      providerHint: "openai",
      label: "OpenAI-style key",
      masked: "sk-••••1234",
      line: 2,
    });
    expect(found[1]).toMatchObject({
      providerHint: "anthropic",
      label: "Anthropic-style key",
      masked: "sk-ant-••••9876",
      line: 4,
    });
  });

  it("detects GitHub, Google, and AWS synthetic keys", () => {
    const pasted = [
      `GH=${SYNTHETIC_GITHUB}`,
      `PAT=${SYNTHETIC_GITHUB_PAT}`,
      `GOOGLE=${SYNTHETIC_GOOGLE}`,
      `AWS=${SYNTHETIC_AWS}`,
    ].join("\n");

    const found = detectApiKeys(pasted);
    expect(found.map((item) => item.providerHint)).toEqual(["github", "github", "google", "aws"]);
    expect(found.map((item) => item.masked)).toEqual([
      "ghp_••••abcd",
      "github_pat_••••efgh",
      "AIza••••WXYZ",
      "AKIA••••7890",
    ]);
  });

  it("ignores ordinary prose, git SHAs, UUIDs, and normal identifiers", () => {
    const prose = [
      "Please review commit 9a975da7c8859b4f2237aaff96e96939c8df29122.",
      "Request ID: 550e8400-e29b-41d4-a716-446655440000",
      "Check docs/architecture.md and run npm --prefix web run check.",
      "Variable name: my_sk_test_value_without_prefix",
    ].join("\n");

    expect(detectApiKeys(prose)).toEqual([]);
  });

  it("masks short strings safely without leaking characters", () => {
    expect(maskApiKey("short")).toBe("••••");
    expect(maskApiKey(SYNTHETIC_OPENAI, "sk-")).toBe("sk-••••1234");
  });

  it("rebuilds text cleanly for removed, stored, and kept candidates while preserving prose", () => {
    const pasted = [
      "Run local smoke check:",
      SYNTHETIC_OPENAI,
      `Fallback ${SYNTHETIC_ANTHROPIC} kept for notes.`,
      "Done.",
    ].join("\n");

    const detected = detectApiKeys(pasted);
    expect(detected).toHaveLength(2);

    const resolved = buildResolvedPasteText(pasted, [
      { start: detected[0]!.start, end: detected[0]!.end, resolution: "removed" },
      { start: detected[1]!.start, end: detected[1]!.end, resolution: "kept" },
    ]);

    expect(resolved).toBe(
      ["Run local smoke check:", `Fallback ${SYNTHETIC_ANTHROPIC} kept for notes.`, "Done."].join("\n"),
    );
    expect(resolved).not.toContain(SYNTHETIC_OPENAI);
  });

  it("collapses extra spaces when removing an inline key between words", () => {
    const pasted = `Use ${SYNTHETIC_OPENAI} here please.`;
    const detected = detectApiKeys(pasted);
    const resolved = buildResolvedPasteText(pasted, [
      { start: detected[0]!.start, end: detected[0]!.end, resolution: "stored" },
    ]);
    expect(resolved).toBe("Use here please.");
  });

  it("scrubs raw secrets from error strings", () => {
    expect(scrubSecretFromText(`failed with ${SYNTHETIC_OPENAI}`, SYNTHETIC_OPENAI)).toBe(
      "failed with [removed]",
    );
  });
});
