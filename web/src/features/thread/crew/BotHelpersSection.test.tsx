import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { FlowSubagentRow } from "../../../generated/FlowSubagentRow";
import { BotHelpersSection } from "./BotHelpersSection";

const ATTEMPT_HELPERS: FlowSubagentRow[] = [
  {
    title: "Trace auth middleware",
    engine: "claude",
    state: "completed",
    source: "native",
    scope: "attempt",
    tokens: { input: 4200, output: 1100, cached: 500, total: 5300, unit: "tokens" },
  },
  {
    title: "Verify migration rollback",
    engine: "codex",
    state: "running",
    source: "crew",
    scope: "attempt",
  },
  {
    title: "Check edge-case parser",
    engine: "gemini",
    state: "failed",
    source: "native",
    scope: "attempt",
  },
];

const SESSION_HELPERS: FlowSubagentRow[] = [
  {
    title: "Explore existing worker schema",
    engine: "codex",
    state: "done",
    source: "linked",
    scope: "session",
  },
];

describe("BotHelpersSection", () => {
  it("renders confirmed attempt helpers collapsed by default, toggles via click and keyboard, formats badges and pills, and never shows token counts", async () => {
    const user = userEvent.setup();
    const { container } = render(
      <BotHelpersSection subagents="reported" helpers={ATTEMPT_HELPERS} />,
    );

    const details = container.querySelector("details.crew-helpers-disc") as HTMLDetailsElement;
    expect(details).not.toBeNull();
    expect(details.open).toBe(false);

    const summary = container.querySelector("summary.crew-helpers-sum") as HTMLElement;
    expect(summary).toHaveTextContent("Helpers (3)");
    expect(summary).toHaveTextContent("Confirmed by task ID");

    // Toggle open via click.
    await user.click(summary);
    expect(details.open).toBe(true);

    // Toggle closed via Enter, open via Space, ignore repeat keydown.
    fireEvent.keyDown(summary, { key: "Enter" });
    expect(details.open).toBe(false);
    fireEvent.keyDown(summary, { key: " ", repeat: true });
    expect(details.open).toBe(false);
    fireEvent.keyDown(summary, { key: " " });
    expect(details.open).toBe(true);

    // Scrubbed titles, source badges, state pills, and isolation note.
    expect(screen.getByText("Trace auth middleware")).toBeInTheDocument();
    expect(screen.getByText("Verify migration rollback")).toBeInTheDocument();
    expect(screen.getByText("Check edge-case parser")).toBeInTheDocument();

    expect(screen.getByText("Claude activity")).toBeInTheDocument();
    expect(screen.getByText("Crew helper")).toBeInTheDocument();
    expect(screen.getByText("Gemini activity")).toBeInTheDocument();

    expect(screen.getByText("Done")).toBeInTheDocument();
    expect(screen.getByText("Running")).toBeInTheDocument();
    expect(screen.getByText("Failed")).toBeInTheDocument();
    expect(
      screen.getByText("Earlier attempt helpers never leak into the next attempt."),
    ).toBeInTheDocument();

    // Never render token counts.
    expect(container.textContent).not.toContain("4200");
    expect(container.textContent).not.toContain("5300");
    expect(container.textContent).not.toContain("tokens");
  });

  it("renders session-scoped helpers at thread level with Not attached attempt slot and never mixes them into attempt helpers", () => {
    const { container } = render(
      <BotHelpersSection subagents="reported" helpers={SESSION_HELPERS} />,
    );

    expect(container.querySelector("details.crew-helpers-disc")).toBeNull();
    expect(screen.getByText("Thread helpers (1)")).toBeInTheDocument();
    expect(screen.getAllByText("Linked to thread").length).toBeGreaterThanOrEqual(2);
    expect(screen.getByText("Explore existing worker schema")).toBeInTheDocument();
    expect(screen.getByText("Attempt helpers")).toBeInTheDocument();
    expect(screen.getByText("Not attached")).toBeInTheDocument();
    expect(
      screen.getByText("Kept at thread level; not attached to a specific attempt."),
    ).toBeInTheDocument();
  });

  it("renders Activity unavailable status when subagents is not_reported and helpers are empty, and never renders 0 helpers", () => {
    render(<BotHelpersSection subagents="not_reported" helpers={[]} />);

    const status = screen.getByRole("status");
    expect(status).toHaveTextContent("Activity unavailable");
    expect(status).toHaveTextContent(
      "This engine or snapshot does not report confirmed helper links.",
    );
    expect(status).toHaveTextContent("Existing summary and commit details remain available.");
    expect(screen.queryByText(/0 helpers/i)).toBeNull();
  });

  it("renders nothing when subagents is reported and helpers are empty", () => {
    const { container } = render(<BotHelpersSection subagents="reported" helpers={[]} />);
    expect(container.firstChild).toBeNull();
  });

  it("keeps mixed attempt and session helpers separated and hides Not attached when attempt helpers exist", () => {
    render(
      <BotHelpersSection
        subagents="reported"
        helpers={[...ATTEMPT_HELPERS, ...SESSION_HELPERS]}
      />,
    );

    expect(screen.getByText(`Helpers (${ATTEMPT_HELPERS.length})`)).toBeInTheDocument();
    expect(screen.getByText("Thread helpers (1)")).toBeInTheDocument();
    expect(screen.queryByText("Not attached")).toBeNull();
  });

  it("normalizes waiting_approval, canceled, stopped, and OpenCode labels cleanly", () => {
    render(
      <BotHelpersSection
        subagents="not_reported"
        helpers={[
          {
            title: "Approve migration step",
            engine: "opencode",
            state: "waiting_approval",
            source: "crew",
            scope: "attempt",
          },
          {
            title: "Cancelled probe",
            engine: "opencode",
            state: "canceled",
            source: "native",
            scope: "attempt",
          },
        ]}
      />,
    );

    expect(screen.getByText("Helpers (2)")).toBeInTheDocument();
    expect(screen.getByText("Waiting on approval")).toBeInTheDocument();
    expect(screen.getByText("Stopped")).toBeInTheDocument();
    expect(screen.getByText("OpenCode activity")).toBeInTheDocument();
    expect(screen.queryByText("Activity unavailable")).toBeNull();
    expect(screen.queryByText(/waiting_approval/i)).toBeNull();
  });
});
