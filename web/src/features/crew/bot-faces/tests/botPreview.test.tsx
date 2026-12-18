import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../../product/state/ui";
import { crewPreviewRoute } from "../../previews";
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

describe("BotFacesPreview and preview route", () => {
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

  it("resolves dev preview routes for bot-faces and renders the Subtle, Expressive and Off controls", () => {
    expect(crewPreviewRoute("#/preview/crew/bot-faces")).toBe("bot-faces");
    expect(crewPreviewRoute("#/preview/crew/crew-bot-faces")).toBe("crew-bot-faces");

    const { container } = render(<BotFacesPreview />);
    expect(container.querySelector("#crew-bot-faces")).not.toBeNull();
    expect(screen.getByRole("radiogroup", { name: "Bot face animations" })).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Subtle" })).toBeChecked();

    fireEvent.click(screen.getByRole("radio", { name: "Off" }));
    expect(useUi.getState().botAnimations).toBe(false);
    expect(screen.getByRole("radio", { name: "Off" })).toBeChecked();

    fireEvent.click(screen.getByRole("radio", { name: "Expressive" }));
    expect(useUi.getState().botAnimations).toBe(true);
    expect(useUi.getState().botAnimMode).toBe("expressive");
    expect(screen.getByRole("radio", { name: "Expressive" })).toBeChecked();
  });
});
