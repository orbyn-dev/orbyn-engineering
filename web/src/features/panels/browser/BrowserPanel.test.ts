// @vitest-environment node
import { describe, expect, it } from "vitest";
import { addRecent, stepZoom } from "./browserModel";

describe("browser helpers", () => {
  it("steps zoom through its stops from anywhere", () => {
    expect(stepZoom(1, true)).toBe(1.25);
    expect(stepZoom(1, false)).toBe(0.75);
    expect(stepZoom(1.1, true)).toBe(1.25);
    expect(stepZoom(2, true)).toBe(2);
    expect(stepZoom(0.5, false)).toBe(0.5);
  });

  it("keeps recent pages newest first and each once", () => {
    const a = "https://example.com/a";
    const b = "http://localhost:3000/b";
    expect(addRecent([a, b], b + "?token=synthetic#fragment")).toEqual([b, a]);
    expect(addRecent([a], "https://user:pass@example.com/private")).toEqual([a]);
    expect(addRecent(Array.from({ length: 60 }, (_, at) => `https://example.com/${at}`), "https://example.com/new")).toHaveLength(50);
  });
});
