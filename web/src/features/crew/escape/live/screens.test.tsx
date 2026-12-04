import { render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ESCAPE_LIVE_FRAMES, ESCAPE_LIVE_SCREENS, escapeIdOfHash, type EscapeLiveFrameId } from "./screens";

vi.mock("./LiveEscapes", async () => {
  const { createElement } = await import("react");
  return {
    LiveEscapes: (props: { view: string; id?: string; panel?: boolean }) =>
      createElement("div", { "data-testid": "escapes" }, `${props.view}|${props.id ?? ""}|${props.panel ? "panel" : "full"}`),
  };
});
vi.mock("./LiveEscapeSettings", async () => {
  const { createElement } = await import("react");
  return { LiveEscapeSettings: () => createElement("div", { "data-testid": "escape-settings" }, "settings") };
});

beforeEach(() => {
  window.location.hash = "";
});
afterEach(() => {
  window.location.hash = "";
});

describe("escapeIdOfHash", () => {
  it("reads the escape a detail frame names in the hash query", () => {
    window.location.hash = "#/preview/crew/escape-detail?id=esc-7";
    expect(escapeIdOfHash()).toBe("esc-7");
  });

  it("is empty when the frame is opened without an id or without a query", () => {
    window.location.hash = "#/preview/crew/escape-detail";
    expect(escapeIdOfHash()).toBe("");
    window.location.hash = "#/preview/crew/escape-detail?other=1";
    expect(escapeIdOfHash()).toBe("");
  });
});

describe("ESCAPE_LIVE_SCREENS", () => {
  it("has a screen for every frame and no other", () => {
    expect(Object.keys(ESCAPE_LIVE_SCREENS).sort()).toEqual([...ESCAPE_LIVE_FRAMES].sort());
  });

  const logFrames: EscapeLiveFrameId[] = ["escape-log", "escape-narrow-window", "escape-empty", "escape-low-sample", "escape-error", "escape-limit"];
  it.each(logFrames)("draws %s as the full log", (frame) => {
    const Screen = ESCAPE_LIVE_SCREENS[frame];
    render(<Screen />);
    expect(screen.getByTestId("escapes")).toHaveTextContent("log||full");
  });

  it("holds the narrow window frame just under 640 px", () => {
    const Screen = ESCAPE_LIVE_SCREENS["escape-narrow-window"];
    render(<Screen />);
    const wrapper = screen.getByTestId("escapes").parentElement;
    expect(wrapper).toHaveStyle({ maxWidth: "600px", width: "100%" });
  });

  it("draws the side-panel frame as the log in panel form", () => {
    const Screen = ESCAPE_LIVE_SCREENS["escape-narrow-panel"];
    render(<Screen />);
    expect(screen.getByTestId("escapes")).toHaveTextContent("log||panel");
  });

  it("draws the dashboard frame as the dashboard view", () => {
    const Screen = ESCAPE_LIVE_SCREENS["escape-dashboard"];
    render(<Screen />);
    expect(screen.getByTestId("escapes")).toHaveTextContent("dashboard||full");
  });

  it("draws the possible frame as the possible view", () => {
    const Screen = ESCAPE_LIVE_SCREENS["escape-possible"];
    render(<Screen />);
    expect(screen.getByTestId("escapes")).toHaveTextContent("possible||full");
  });

  const detailFrames = ESCAPE_LIVE_FRAMES.filter((frame) => frame.startsWith("escape-detail") || frame.startsWith("escape-check-") || ["escape-confirmed", "escape-dismissed", "escape-gap"].includes(frame));
  it.each(detailFrames)("draws %s as the detail of the escape the hash names", (frame) => {
    window.location.hash = "#/preview/crew/x?id=esc-42";
    const Screen = ESCAPE_LIVE_SCREENS[frame];
    render(<Screen />);
    expect(screen.getByTestId("escapes")).toHaveTextContent("detail|esc-42|full");
  });

  it("draws a detail frame with an empty id when the hash names none", () => {
    const Screen = ESCAPE_LIVE_SCREENS["escape-detail"];
    render(<Screen />);
    expect(screen.getByTestId("escapes")).toHaveTextContent("detail||full");
  });

  it("draws the settings frame as the escape settings page", () => {
    const Screen = ESCAPE_LIVE_SCREENS["escape-settings"];
    render(<Screen />);
    expect(screen.getByTestId("escape-settings")).toHaveTextContent("settings");
  });
});
