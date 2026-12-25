import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { createCursorThreadMock } from "../../../mock/cursorThread";
import { CREW_ROLE_TOOLTIP, CrewRoleNote, crewRoleLabel } from "./CrewRole";
import { setCursorThreadApi } from "./api";
import { EngineNote } from "./EngineNote";

afterEach(() => setCursorThreadApi(null));

describe("the Engine row of Details", () => {
  it("shows the engine's name and the notice once it has been answered", async () => {
    setCursorThreadApi(createCursorThreadMock({ acknowledged: true }));
    render(<EngineNote projectId="p" engine="cursor" engineName="Cursor" />);
    expect(await screen.findByText("Cursor does not ask before acting. Its own sandbox applies.")).toBeVisible();
    expect(screen.getByText("Engine")).toBeVisible();
    // A note, not a button.
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("is drawn for every engine: another engine shows its name and the model under it, never the notice", async () => {
    setCursorThreadApi(createCursorThreadMock({ acknowledged: true }));
    render(<EngineNote projectId="p" engine="claude" engineName="Claude Code" modelName="Opus 5.5" />);
    expect(screen.getByText("Engine")).toBeVisible();
    expect(screen.getByText("Claude Code")).toBeVisible();
    expect(screen.getByText("Opus 5.5")).toBeVisible();
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByText(/does not ask/)).toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("adds the notice only for an engine that has one and only once it has been answered", async () => {
    setCursorThreadApi(createCursorThreadMock({ acknowledged: false }));
    const before = render(<EngineNote projectId="p" engine="cursor" engineName="Cursor" />);
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByText("Cursor")).toBeVisible();
    expect(screen.queryByText(/does not ask/)).toBeNull();
    before.unmount();
    setCursorThreadApi(null);
    render(<EngineNote projectId="p" engine="cursor" engineName="Cursor" />);
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByText("Engine")).toBeVisible();
    expect(screen.queryByText(/does not ask/)).toBeNull();
  });

  it("unmanaged-thread-details: uses Orbyn's own reason for another engine the service has a notice for", async () => {
    setCursorThreadApi(createCursorThreadMock({ acknowledged: true, engines: ["kiro"] }));
    render(<EngineNote projectId="p" engine="kiro" engineName="Kiro" />);
    expect(await screen.findByText("Orbyn cannot ask before Kiro acts.")).toBeVisible();
    expect(screen.queryByText(/sandbox/i)).toBeNull();
  });

  it("lets the safety sentence wrap and keeps its full text as the title", async () => {
    setCursorThreadApi(createCursorThreadMock({ acknowledged: true, engines: ["kiro"] }));
    render(<EngineNote projectId="p" engine="kiro" engineName="Kiro" />);
    const note = await screen.findByText("Orbyn cannot ask before Kiro acts.");
    expect(note).toHaveClass("wrap");
    expect(note).toHaveAttribute("title", "Orbyn cannot ask before Kiro acts.");
  });

  it("draws an engine's name as plain text", () => {
    render(<EngineNote projectId="p" engine="x" engineName="<b>Bold</b>" modelName="<i>m</i>" />);
    expect(document.querySelector("b, i")).toBeNull();
  });

  it("renders ProviderLogo with data-provider for cursor, claude, kiro, and custom fallback for unknown engines", () => {
    const cases: Array<{ engine: string; engineName: string; expected: string }> = [
      { engine: "cursor", engineName: "Cursor", expected: "cursor" },
      { engine: "claude", engineName: "Claude Code", expected: "claude" },
      { engine: "kiro", engineName: "Kiro", expected: "kiro" },
      { engine: "unknown-agent", engineName: "Unknown Agent", expected: "custom" },
    ];
    for (const testCase of cases) {
      const { container, unmount } = render(
        <EngineNote projectId="p" engine={testCase.engine} engineName={testCase.engineName} />,
      );
      const logo = container.querySelector("svg.provider-logo");
      expect(logo).toHaveAttribute("data-provider", testCase.expected);
      expect(logo).toHaveAttribute("width", "16");
      expect(logo).toHaveAttribute("height", "16");
      unmount();
    }
  });

  it("preserves instance_of brand resolution for named provider instances via engineIdentity", () => {
    const { container } = render(
      <EngineNote
        projectId="p"
        engine="personal"
        engineName="Claude Code · Personal"
        engineIdentity={{ id: "personal", instance_of: "claude", name: "Claude Code · Personal" }}
      />,
    );
    const logo = container.querySelector("svg.provider-logo");
    expect(logo).toHaveAttribute("data-provider", "claude");
    expect(logo).toHaveAttribute("width", "16");
    expect(logo).toHaveAttribute("height", "16");
  });
});

describe("Reviewer only", () => {
  it("labels an engine that may only review, with and no other", () => {
    expect(crewRoleLabel({ crew_role: "reviewer_only" })).toBe("Reviewer only");
    expect(crewRoleLabel({ crew_role: "any" })).toBeNull();
    expect(crewRoleLabel({})).toBeNull();
    expect(crewRoleLabel(null)).toBeNull();
    render(<CrewRoleNote engine={{ crew_role: "reviewer_only", crew_role_reason: "Not yet confined for writing work" }} />);
    // The tooltip is the service's own reason, shown as an attribute (plain text).
    const chip = screen.getByText("Reviewer only");
    expect(chip.closest(".ct-role")).toHaveAttribute("title", "Not yet confined for writing work");
    expect(chip.closest(".ct-role")).toHaveAttribute("tabindex", "0");
  });

  it("falls back to Crew's own words when the service sends no reason", () => {
    expect(CREW_ROLE_TOOLTIP).toBe("Orbyn cannot ask before it acts");
    render(<CrewRoleNote engine={{ crew_role: "reviewer_only", crew_role_reason: null }} />);
    expect(screen.getByText("Reviewer only").closest(".ct-role")).toHaveAttribute("title", "Orbyn cannot ask before it acts");
  });

  it("draws nothing for any, and the reason is plain text", () => {
    const none = render(<CrewRoleNote engine={{ crew_role: "any", crew_role_reason: "x" }} />);
    expect(none.container).toBeEmptyDOMElement();
    none.unmount();
    render(<CrewRoleNote engine={{ crew_role: "reviewer_only", crew_role_reason: "<b>hi</b>" }} />);
    expect(document.querySelector("b")).toBeNull();
  });
});
