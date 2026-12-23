import { describe, expect, it } from "vitest";
import {
  formatSecretPreview,
  scanComposerSecrets,
  vaultComposerSecrets,
} from "./composerSecretScan";

// Synthetic test credentials only — never real secrets.
const SYNTHETIC_ANTHROPIC = `sk-ant-api03-testfake${"0".repeat(16)}4f2a`;
const SYNTHETIC_OPENAI = `sk-proj-testfake${"0".repeat(18)}9b1c`;
const SYNTHETIC_GITHUB_CLASSIC = `ghp_${"A".repeat(22)}7d3e`;
const SYNTHETIC_GITHUB_PAT = `github_pat_${"B".repeat(24)}8e4f`;
const SYNTHETIC_AWS = "AKIAIOSFODNN7EXAMPLE";
const SYNTHETIC_SLACK_BOT = ["xoxb", "1234567890", "123456789012", "fakeTokenValue99ab"].join("-");
const SYNTHETIC_GOOGLE = `AIza${"C".repeat(31)}5c6d`;
const SYNTHETIC_PEM_BLOCK = [
  "-----BEGIN RSA PRIVATE KEY-----",
  "MIIEpAIBAAKCAQEAtestfakebodyline1",
  "MIIEpAIBAAKCAQEAtestfakebodyline2",
  "-----END RSA PRIVATE KEY-----",
].join("\n");
const SYNTHETIC_PEM_HEADER = "-----BEGIN PRIVATE KEY-----";
const SYNTHETIC_JWT_TOKEN =
  "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkZha2UifQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
const SYNTHETIC_BEARER_JWT = `Bearer ${SYNTHETIC_JWT_TOKEN}`;

describe("composerSecretScan (#4580)", () => {
  it("detects all supported secret kinds with redacted previews and never echoes raw secrets", () => {
    const sample = [
      `ANTHROPIC_API_KEY=${SYNTHETIC_ANTHROPIC}`,
      `OPENAI_API_KEY=${SYNTHETIC_OPENAI}`,
      `GH_TOKEN=${SYNTHETIC_GITHUB_CLASSIC}`,
      `GH_PAT=${SYNTHETIC_GITHUB_PAT}`,
      `AWS_ACCESS_KEY_ID=${SYNTHETIC_AWS}`,
      `SLACK_BOT_TOKEN=${SYNTHETIC_SLACK_BOT}`,
      `GOOGLE_API_KEY=${SYNTHETIC_GOOGLE}`,
      SYNTHETIC_PEM_BLOCK,
      `Authorization: ${SYNTHETIC_BEARER_JWT}`,
    ].join("\n");

    const findings = scanComposerSecrets(sample);

    expect(findings.map((item) => item.kind)).toEqual([
      "anthropic_key",
      "openai_key",
      "github_token",
      "github_token",
      "aws_access_key",
      "slack_token",
      "google_api_key",
      "private_key",
      "bearer_jwt",
    ]);

    expect(findings[0]).toMatchObject({
      kind: "anthropic_key",
      label: "Anthropic API key",
      preview: "sk-ant-…4f2a",
      placeholder: "{{secret:anthropic_key_1}}",
    });
    expect(findings[1]).toMatchObject({
      kind: "openai_key",
      label: "OpenAI API key",
      preview: "sk-proj-…9b1c",
      placeholder: "{{secret:openai_key_1}}",
    });
    expect(findings[2]).toMatchObject({
      kind: "github_token",
      preview: "ghp_…7d3e",
      placeholder: "{{secret:github_token_1}}",
    });
    expect(findings[3]).toMatchObject({
      kind: "github_token",
      preview: "github_pat_…8e4f",
      placeholder: "{{secret:github_token_2}}",
    });
    expect(findings[4]).toMatchObject({
      kind: "aws_access_key",
      preview: "AKIA…MPLE",
      placeholder: "{{secret:aws_access_key_1}}",
    });
    expect(findings[5]).toMatchObject({
      kind: "slack_token",
      preview: "xoxb-…99ab",
      placeholder: "{{secret:slack_token_1}}",
    });
    expect(findings[6]).toMatchObject({
      kind: "google_api_key",
      preview: "AIza…5c6d",
      placeholder: "{{secret:google_api_key_1}}",
    });
    expect(findings[7]).toMatchObject({
      kind: "private_key",
      preview: "-----BEGIN …KEY-----",
      placeholder: "{{secret:private_key_1}}",
    });
    expect(findings[8]).toMatchObject({
      kind: "bearer_jwt",
      preview: "Bearer eyJ…sw5c",
      placeholder: "{{secret:bearer_jwt_1}}",
    });

    const serialized = JSON.stringify(findings);
    for (const raw of [
      SYNTHETIC_ANTHROPIC,
      SYNTHETIC_OPENAI,
      SYNTHETIC_GITHUB_CLASSIC,
      SYNTHETIC_GITHUB_PAT,
      SYNTHETIC_AWS,
      SYNTHETIC_SLACK_BOT,
      SYNTHETIC_GOOGLE,
      "MIIEpAIBAAKCAQEAtestfakebodyline1",
      SYNTHETIC_JWT_TOKEN,
    ]) {
      expect(serialized).not.toContain(raw);
    }
  });

  it("detects standalone PEM private key headers as well as full blocks", () => {
    const findings = scanComposerSecrets(`Here is my key:\n${SYNTHETIC_PEM_HEADER}\n`);
    expect(findings).toHaveLength(1);
    expect(findings[0]?.kind).toBe("private_key");
    expect(findings[0]?.preview).toBe("-----BEGIN …KEY-----");
  });

  it("redacts truncated PEM private key bodies without swallowing following prose", () => {
    const truncated = [
      "-----BEGIN RSA PRIVATE KEY-----",
      "MIIEpAIBAAKCAQEAtestfakebodyline1",
      "MIIEpAIBAAKCAQEAtestfakebodyline2",
      "",
      "Please review the config above.",
    ].join("\n");

    const findings = scanComposerSecrets(truncated);
    expect(findings).toHaveLength(1);
    expect(findings[0]?.kind).toBe("private_key");

    const vaulted = vaultComposerSecrets(truncated, findings);
    expect(vaulted).toBe("{{secret:private_key_1}}\n\nPlease review the config above.");
    expect(vaulted).not.toContain("MIIEpAIBAAKCAQEAtestfakebodyline1");
    expect(vaulted).not.toContain("MIIEpAIBAAKCAQEAtestfakebodyline2");
  });

  it("keeps prose intact between two PEM blocks even when the first is truncated", () => {
    const draft = [
      "-----BEGIN RSA PRIVATE KEY-----",
      "MIIEpAIBAAKCAQEAfirsttruncatedbody",
      "",
      "Unrelated prose between two keys.",
      "",
      "-----BEGIN EC PRIVATE KEY-----",
      "MHcCAQEEIfakesecondkeybodycontent1234",
      "-----END EC PRIVATE KEY-----",
    ].join("\n");

    const findings = scanComposerSecrets(draft);
    expect(findings).toHaveLength(2);
    expect(findings.map((item) => item.placeholder)).toEqual([
      "{{secret:private_key_1}}",
      "{{secret:private_key_2}}",
    ]);

    const vaulted = vaultComposerSecrets(draft, findings);
    expect(vaulted).toBe(
      [
        "{{secret:private_key_1}}",
        "",
        "Unrelated prose between two keys.",
        "",
        "{{secret:private_key_2}}",
      ].join("\n"),
    );
  });

  it("detects case-insensitive bearer JWTs and bare/assigned JWTs without double-matching", () => {
    const draft = [
      `Authorization: bearer ${SYNTHETIC_JWT_TOKEN}`,
      `JWT=${SYNTHETIC_JWT_TOKEN}`,
    ].join("\n");

    const findings = scanComposerSecrets(draft);
    expect(findings.map((item) => item.kind)).toEqual(["bearer_jwt", "jwt_token"]);
    expect(findings[0]?.preview).toBe("Bearer eyJ…sw5c");
    expect(findings[1]?.preview).toBe("eyJ…sw5c");

    const vaulted = vaultComposerSecrets(draft, findings);
    expect(vaulted).toBe(
      [
        "Authorization: bearer {{secret:bearer_jwt_1}}",
        "JWT={{secret:jwt_token_1}}",
      ].join("\n"),
    );
    expect(scanComposerSecrets(vaulted)).toEqual([]);
  });

  it("vaults all detected secrets into safe placeholders and leaves zero raw credentials behind", () => {
    const draft = [
      `Use ${SYNTHETIC_ANTHROPIC} and ${SYNTHETIC_SLACK_BOT}`,
      `Header: Authorization: ${SYNTHETIC_BEARER_JWT}`,
      SYNTHETIC_PEM_BLOCK,
    ].join("\n");

    const findings = scanComposerSecrets(draft);
    const vaulted = vaultComposerSecrets(draft, findings);

    expect(vaulted).toBe(
      [
        "Use {{secret:anthropic_key_1}} and {{secret:slack_token_1}}",
        "Header: Authorization: Bearer {{secret:bearer_jwt_1}}",
        "{{secret:private_key_1}}",
      ].join("\n"),
    );

    // Re-scanning the vaulted draft must produce zero findings.
    expect(scanComposerSecrets(vaulted)).toEqual([]);
  });

  it("increments placeholder indices past existing vaulted placeholders in the draft", () => {
    const draft = `First {{secret:openai_key_1}}, second ${SYNTHETIC_OPENAI}`;
    const findings = scanComposerSecrets(draft);
    expect(findings).toHaveLength(1);
    expect(findings[0]?.placeholder).toBe("{{secret:openai_key_2}}");
    expect(vaultComposerSecrets(draft, findings)).toBe(
      "First {{secret:openai_key_1}}, second {{secret:openai_key_2}}",
    );
  });

  it("ignores ordinary prose, git SHAs, UUIDs, and tokens embedded inside longer identifiers", () => {
    const benign = [
      "Commit 4f8a9c1e2b3d4a5f6e7d8c9b0a1f2e3d4c5b6a7d",
      "UUID 550e8400-e29b-41d4-a716-446655440000",
      "Short prefix sk-ant-short or xoxb-123",
      `prefix_${SYNTHETIC_OPENAI}`,
      "Already vaulted {{secret:anthropic_key_1}}",
    ].join("\n");

    expect(scanComposerSecrets(benign)).toEqual([]);
  });

  it("produces deterministic non-reversible fingerprint ids across identical scans", () => {
    const a = scanComposerSecrets(`Key: ${SYNTHETIC_ANTHROPIC}`);
    const b = scanComposerSecrets(`Different prose: ${SYNTHETIC_ANTHROPIC}`);
    expect(a[0]?.id).toBe(b[0]?.id);
    expect(a[0]?.id).not.toContain("testfake");
  });

  it("formats short strings safely in formatSecretPreview", () => {
    expect(formatSecretPreview("short")).toBe("…");
    expect(formatSecretPreview(SYNTHETIC_ANTHROPIC, "sk-ant-")).toBe("sk-ant-…4f2a");
  });
});
