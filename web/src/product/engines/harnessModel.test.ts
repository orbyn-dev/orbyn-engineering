import { describe, expect, it } from "vitest";
import { parseHarnessModel, splitHarnessModelRef } from "./harnessModel";

describe("harnessModel helpers", () => {
  it("splits on the last middot so profile names containing middots parse cleanly", () => {
    const parsed = parseHarnessModel({
      id: "work-anthropic:claude-sonnet-4-6",
      label: "Work · Anthropic · claude-sonnet-4-6",
      description: null,
      supports_tools: true,
    });
    expect(parsed).toEqual({
      profileId: "work-anthropic",
      profileName: "Work · Anthropic",
      modelName: "claude-sonnet-4-6",
      brand: "claude",
      detail: "Coding tools verified",
    });
  });

  it("extracts profileId and modelId for known profiles while preserving colons inside model ids", () => {
    expect(splitHarnessModelRef("local-ollama:qwen2.5-coder:7b", ["local-ollama"])).toEqual({
      profileId: "local-ollama",
      modelId: "qwen2.5-coder:7b",
    });
    expect(splitHarnessModelRef("qwen2.5-coder:7b", ["local-ollama"])).toEqual({
      profileId: null,
      modelId: "qwen2.5-coder:7b",
    });
  });
});
