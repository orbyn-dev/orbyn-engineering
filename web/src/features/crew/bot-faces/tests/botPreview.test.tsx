import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../../product/state/ui";
import BotFacesPreview from "../preview/preview";

beforeEach(() => {
  localStorage.clear();
  window.location.hash = "";
  useUi.setState({ botAnimations: true, botAnimMode: "subtle" });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("BotFacesPreview", () => {
  it("replays the preview’s sample events only on demand", () => {
    const { container } = render(<BotFacesPreview />);
    expect(container.querySelector("[data-reaction]")).toBeNull();
    expect(container.querySelector("[data-reaction-static]")).toBeNull();
    expect(container.querySelectorAll("[data-bot-load-face]")).toHaveLength(20);
    expect(container.querySelectorAll(".bfp-identity .bf-root")).toHaveLength(6);
    fireEvent.click(screen.getByRole("button", { name: "Replay reactions" }));
    for (const kind of ["assigned", "reading", "building", "waiting", "handoff", "verified", "failure"]) {
      expect(container.querySelector(`[data-reaction="${kind}"]`)).toBeInTheDocument();
      expect(container.querySelector(`[data-reaction-static="${kind}"]`)).toBeInTheDocument();
    }
    expect(container.querySelector('[data-reaction="handoff"][data-reaction-side="sender"]')).toBeInTheDocument();
    expect(container.querySelector('[data-reaction="handoff"][data-reaction-side="recipient"]')).toBeInTheDocument();
    expect(container.querySelector('[data-reaction="handoff"][data-reaction-side="sender"][data-reaction-direction="right"]')).toBeInTheDocument();
    expect(container.querySelector('[data-reaction="handoff"][data-reaction-side="sender"][data-reaction-direction="down"]')).toBeInTheDocument();
    expect(container.querySelectorAll("[data-bot-load-face] [data-reaction]")).toHaveLength(20);
    expect(container.querySelectorAll(".bfp-mini [data-reaction], .bfp-mini [data-reaction-static]")).toHaveLength(0);
    fireEvent.click(screen.getByRole("radio", { name: "Off" }));
    expect(container.querySelector("[data-reaction]")).toBeNull();
    // The static cards keep their Off alternative while the replay event is held.
    expect(container.querySelector('[data-reaction-static="assigned"]')).toBeInTheDocument();
  });
});
