import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactElement } from "react";
import { beforeAll, describe, expect, it } from "vitest";
import type { Scenario } from "../../../mock/api";
import { installMockFetch } from "../../test-support";
import { useConnection } from "../../product/state/connection";
import { CrewSettingsSection } from "./autopilot/approvals/CrewSettings";
import { FlowZoom } from "./flow/live/FlowZoom";
import { NeedsYouInbox } from "./needsyou/NeedsYouInbox";
import { auditA11y } from "./shared/a11yAudit.test-support";

/**
 * The accessibility pass over the live Crew screens: the Inbox with its question rows and chips, the task
 * zoom, and Settings › Crew. Each is rendered on the real routes (the mock service) and audited for what a
 * keyboard or a screen reader meets that needs no layout: names on every control, heading order, ids and references that
 * resolve, no positive tabindex. The chips are then driven by keyboard alone.
 */
beforeAll(async () => {
  installMockFetch();
  // App's first import is the cold module graph of the whole app; under a full-suite run it passes the 10 s default hook timeout.
  await import("../../app/App");
}, 60_000);

function open(scenario: Scenario, ui: ReactElement) {
  installMockFetch().reset(scenario);
  useConnection.setState({ remote: false });
  window.location.hash = "";
  return render(ui);
}

describe("the live Crew screens pass the structural audit", () => {
  it("Inbox with its question rows", async () => {
    const { container } = open("crew-inbox-question", <NeedsYouInbox />);
    const list = await screen.findByRole("list", { name: "Needs you" });
    await within(list).findAllByRole("listitem");
    expect(auditA11y(container)).toEqual([]);
  });

  it("Task zoom", async () => {
    const { container } = open("crew", <FlowZoom id="task-redirect" onBack={() => undefined} />);
    await screen.findByRole("list", { name: "Stages" });
    expect(auditA11y(container)).toEqual([]);
  });

  it("Settings › Crew, with its heading order", async () => {
    const { container } = open("crew", <CrewSettingsSection />);
    await waitFor(() => expect(container.querySelector("h2")).not.toBeNull());
    expect(auditA11y(container)).toEqual([]);
  });
});

describe("the filter chips work by keyboard alone", () => {
  it("Inbox: Tab reaches the Questions chip and Enter shows only the questions", async () => {
    const user = userEvent.setup();
    open("crew-inbox-question", <NeedsYouInbox />);
    const group = await screen.findByRole("group", { name: "Filter the inbox" });
    const questions = within(group).getByRole("button", { name: /^Questions/ });
    expect(questions).toHaveAttribute("aria-pressed", "false");
    for (let i = 0; i < 30 && document.activeElement !== questions; i += 1) await user.tab();
    expect(questions).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(within(group).getByRole("button", { name: /^Questions/ })).toHaveAttribute("aria-pressed", "true");
    const list = screen.getByRole("list", { name: "Needs you" });
    for (const row of within(list).getAllByRole("listitem")) expect(row).toHaveAttribute("data-kind", "questions");
  });
});
