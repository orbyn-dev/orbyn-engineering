// @vitest-environment node
import { describe, expect, it } from "vitest";
import { appLabel } from "./deviceCopy";

describe("appLabel", () => {
  it("formats Engineering, Compute and Planner apps", () => {
    expect(appLabel({ app: "engineering" })).toBe("Orbyn Engineering");
    expect(appLabel({ app: "compute" })).toBe("Orbyn Compute");
    expect(appLabel({ app: "planner" })).toBe("Orbyn Planner");
  });

  it("falls back cleanly for unknown, blank or prototype-named app values", () => {
    expect(appLabel({ app: "desktop" })).toBe("Orbyn desktop");
    expect(appLabel({ app: "" })).toBe("Orbyn");
    expect(appLabel({ app: "   " })).toBe("Orbyn");
    expect(appLabel({ app: "constructor" })).toBe("Orbyn constructor");
    expect(appLabel({ app: "toString" })).toBe("Orbyn toString");
  });
});
