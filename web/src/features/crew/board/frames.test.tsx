import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { auditA11y } from "../shared/a11yAudit.test-support";
import { openFrame } from "../shared/test-support";
import { BOARD_FRAMES } from "./names";
import { BOARD_SCREENS } from "./screens";

const SHOWS: Record<string, string[]> = {
  "acp-status-crew-reviewer-picker": [
    "Add reviewer lane",
    "Use next in the auth redirect · Reviewer",
    "Reviewer only engines may review. They are never offered for a brief that writes.",
    "Claude Code",
    "Kiro",
    "Kimi Code",
    "Codex",
    "Goose",
    "Ready",
    "Unmanaged",
    "Not verified",
    "Reviewer only",
    "Needs sign-in",
    "Not found",
  ],
  "acp-status-crew-reviewer-picker-narrow": [
    "Add reviewer lane",
    "Use next in the auth redirect · Reviewer",
    "Reviewer only engines may review. They are never offered for a brief that writes.",
    "Kiro",
    "Ready",
    "Unmanaged",
    "Not verified",
    "Reviewer only",
    "Needs sign-in",
    "Not found",
  ],
};

describe("Crew board picker frames (Pass 508)", () => {
  it("builds every frame of the slice", () => {
    expect(new Set(Object.keys(BOARD_SCREENS))).toEqual(new Set(BOARD_FRAMES));
    expect(BOARD_FRAMES).toHaveLength(2);
  });

  it.each(BOARD_FRAMES)("#/preview/crew/%s draws its state, passes structural a11y, and sends no request", async (name) => {
    const { container, fetchSpy } = await openFrame(name);
    for (const text of SHOWS[name] ?? []) expect(container.textContent).toContain(text);
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(container.querySelector(`[data-frame="${name}"]`)).not.toBeNull();
    expect(auditA11y(screen.getByRole("dialog", { name: "Add reviewer lane" }))).toEqual([]);
  });

  it("renders the narrow frame inside a 360px frame with .rv-narrow stacked layout", async () => {
    const { container } = await openFrame("acp-status-crew-reviewer-picker-narrow");
    const frame = container.querySelector<HTMLElement>(".cx-frame");
    expect(frame?.style.width).toBe("360px");
    expect(screen.getByRole("dialog", { name: "Add reviewer lane" })).toHaveClass("rv-dialog", "rv-narrow");
  });
});
