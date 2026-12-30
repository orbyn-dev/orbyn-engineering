import { beforeEach, describe, expect, it } from "vitest";
import { applyTheme, useUi } from "./ui";

const root = document.documentElement;

beforeEach(() => {
  root.removeAttribute("style");
  useUi.setState({ darkPreset: null, lightPreset: null, customColors: {} });
});

describe("applyTheme presets", () => {
  it("leaves Dim to tokens.css: a data-preset and no inline colours", () => {
    useUi.setState({ darkPreset: "dim" });
    applyTheme("dark");
    expect(root.dataset.preset).toBe("dim");
    expect(root.style.getPropertyValue("--color-background")).toBe("");
  });

  it("lets a custom colour override Dim", () => {
    useUi.setState({ darkPreset: "dim", customColors: { "--color-background": "#202020" } });
    applyTheme("dark");
    expect(root.style.getPropertyValue("--color-background")).toBe("#202020");
  });

  it("still applies the other presets inline and clears the marker without one", () => {
    useUi.setState({ darkPreset: "dusk" });
    applyTheme("dark");
    expect(root.dataset.preset).toBe("dusk");
    expect(root.style.getPropertyValue("--color-background")).toBe("#14161c");
    useUi.setState({ darkPreset: null });
    applyTheme("dark");
    expect(root.dataset.preset).toBeUndefined();
  });
});

describe("applyTheme ui scale", () => {
  it.each([
    { uiSize: 14, zoom: "0.875", scale: "0.875" },
    { uiSize: 16, zoom: "", scale: "1" },
    { uiSize: 18, zoom: "1.125", scale: "1.125" },
    { uiSize: 20, zoom: "1.25", scale: "1.25" },
  ])("sets --ui-scale=$scale and zoom='$zoom' for uiSize=$uiSize", ({ uiSize, zoom, scale }) => {
    const base = useUi.getState().typography;
    useUi.setState({ typography: { ...base, uiSize } });
    applyTheme("light");
    expect(root.style.getPropertyValue("zoom")).toBe(zoom);
    expect(root.style.getPropertyValue("--ui-scale")).toBe(scale);
  });

  it("falls back to scale 1 when uiSize is not positive or finite", () => {
    const base = useUi.getState().typography;
    useUi.setState({ typography: { ...base, uiSize: 0 } });
    applyTheme("light");
    expect(root.style.getPropertyValue("zoom")).toBe("");
    expect(root.style.getPropertyValue("--ui-scale")).toBe("1");
    useUi.setState({ typography: { ...base, uiSize: 16 } });
  });
});
