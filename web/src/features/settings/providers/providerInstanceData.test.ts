// @vitest-environment node
import { describe, expect, it } from "vitest";
import { accentColor, newInstanceId, patchInstance, readInstance, validInstanceId } from "./providerInstanceData";

describe("provider instance edits", () => {
  it("preserves peer records and unknown fields when editing one disabled instance", () => {
    const peer = { id: "other", driver: "codex", future: { nested: true }, args: ["literal space"] };
    const mine = { id: "work", driver: "claude", enabled: false, name: "old", future: 42 };
    const result = patchInstance([peer, mine, { opaque: "forward record" }], "work", { name: "Work" });
    expect(result).toEqual([peer, { ...mine, name: "Work" }, { opaque: "forward record" }]);
    expect(result[0]).toBe(peer); expect(mine.name).toBe("old");
    expect(readInstance(mine)?.enabled).toBe(false);
  });
  it("clears only selected optional fields without normalizing other values", () => {
    expect(patchInstance([{ id: "work", driver: "acp-one", name: "Work", program: "old", args: ["--name", "space stays"] }], "work", { program: undefined }))
      .toEqual([{ id: "work", driver: "acp-one", name: "Work", args: ["--name", "space stays"] }]);
  });
  it("refuses missing or ambiguous identities rather than adding or fanout", () => {
    expect(() => patchInstance([], "gone", { enabled: false })).toThrow(/instance changed/);
    expect(() => patchInstance([{ id: "same", driver: "one" }, { id: "same", driver: "two" }], "same", { name: "x" })).toThrow(/instance changed/);
  });
  it("derives collision-free instance ids separately from driver identities", () => {
    const id = newInstanceId("claude", "  Work Space  ", new Set(["claude_work_space"]));
    expect(id).toBe("claude_work_space_2"); expect(validInstanceId(id)).toBe(true);
    expect(validInstanceId("../engine")).toBe(false); expect(validInstanceId("x".repeat(65))).toBe(false);
  });
  it("normalizes only valid hex accent values", () => {
    expect(accentColor("#ABCDEF")).toBe("#abcdef"); expect(accentColor("red")).toBeNull(); expect(accentColor("url(x)")).toBeNull();
  });
});

import {
  formatArgs,
  isSecretLikeEnvKey,
  parseArgs,
  validAuthMethod,
  validGcpLocation,
  validGcpProject,
  validServerUrl,
} from "./providerInstanceData";
describe("launch arguments as one line", () => {
  it("keeps an argument with spaces together and round-trips", () => {
    const args = ["--add-dir", "~/My Code", "--flag=\"x\"", ""];
    expect(parseArgs(formatArgs(args))).toEqual(args);
    expect(parseArgs("--add-dir ~/Documents/Github")).toEqual(["--add-dir", "~/Documents/Github"]);
  });
});

describe("extended instance fields", () => {
  it("reads and preserves extended fields on ProviderInstance", () => {
    const parsed = readInstance({
      id: "oc_team",
      driver: "opencode",
      enabled: true,
      environment: { NODE_ENV: "production" },
      projects: ["p-app"],
      server_url: "https://opencode.internal:4096",
      auth_method: "enterprise",
      gcp_project: "acme-prod",
      gcp_location: "us-central1",
      launch_args: ["--verbose"],
    });
    expect(parsed).toEqual({
      id: "oc_team",
      driver: "opencode",
      enabled: true,
      environment: { NODE_ENV: "production" },
      projects: ["p-app"],
      server_url: "https://opencode.internal:4096",
      auth_method: "enterprise",
      gcp_project: "acme-prod",
      gcp_location: "us-central1",
      launch_args: ["--verbose"],
    });
  });

  it("flags secret-like environment keys and validates provider-specific inputs", () => {
    expect(isSecretLikeEnvKey("OPENAI_API_KEY")).toBe(true);
    expect(isSecretLikeEnvKey("GITHUB_TOKEN")).toBe(true);
    expect(isSecretLikeEnvKey("DB_PASSWORD")).toBe(true);
    expect(isSecretLikeEnvKey("CLIENT_SECRET")).toBe(true);
    expect(isSecretLikeEnvKey("NODE_ENV")).toBe(false);

    expect(validServerUrl("")).toBe(true);
    expect(validServerUrl("https://opencode.internal:4096")).toBe(true);
    expect(validServerUrl("https://user:pass@opencode.internal")).toBe(false);
    expect(validServerUrl("ftp://opencode.internal")).toBe(false);

    expect(validAuthMethod("device_code")).toBe(true);
    expect(validAuthMethod("Bad Method")).toBe(false);
    expect(validGcpProject("example.com:my-proj-1")).toBe(true);
    expect(validGcpProject("bad project!")).toBe(false);
    expect(validGcpLocation("us-central1")).toBe(true);
    expect(validGcpLocation("us central")).toBe(false);
  });
});
