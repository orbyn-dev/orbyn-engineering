import { act, render } from "@testing-library/react";
import { beforeAll, describe, expect, it } from "vitest";
import type { Scenario } from "../../../mock/api";
import { installMockFetch } from "../../test-support";
import { useConnection } from "../../product/state/connection";
import { CrewSettingsSection } from "./autopilot/approvals/CrewSettings";
import { auditA11y } from "./shared/a11yAudit.test-support";

/**
 * The structural accessibility audit over every Settings › Crew sub-page (areas, thresholds, capacity, coverage, dashboard,
 * escapes, the lessons pages and the backtest pages), each on its real route against the mock service. A page whose id the
 * mock does not know draws its own error or empty state, which is audited too.
 */
beforeAll(async () => {
  installMockFetch();
  // App's first import is the cold module graph of the whole app; under a full-suite run it passes the 10 s default hook timeout.
  await import("../../app/App");
}, 60_000);

const PAGES: [string, Scenario][] = [
  ["areas?repo=p-app", "crew"],
  ["areas/thresholds?repo=p-app", "crew"],
  ["capacity?repo=p-app", "crew-capacity"],
  ["capacity/coverage?repo=p-app", "crew-capacity"],
  ["dashboard?repo=p-app", "crew"],
  ["escapes?repo=p-app", "crew-escapes"],
  ["escapes/possible?repo=p-app", "crew-escapes"],
  ["escapes/settings", "crew-escapes"],
  ["escapes/detail?id=esc-1", "crew-escapes"],
  ["oracle?repo=p-app", "crew-oracle"],
  ["oracle/report?repo=p-app", "crew-oracle-report"],
  ["backtest", "crew-backtest"],
  ["backtest/estimate", "crew-backtest"],
  ["backtest/report?id=run-4n", "crew-backtest"],
  ["lessons?repo=p-app", "crew-lessons"],
  ["lessons/lesson?repo=p-app&id=les-returnto", "crew-lessons"],
  ["lessons/add?repo=p-app", "crew-lessons"],
  ["lessons/proposal?repo=p-app&id=prop-1", "crew-lessons"],
];

describe("every Settings › Crew sub-page passes the structural audit", () => {
  it.each(PAGES)("#/settings/crew/%s", async (path, scenario) => {
    installMockFetch().reset(scenario);
    useConnection.setState({ remote: false, crewPreview: true });
    window.location.hash = `#/settings/crew/${path}`;
    const { container } = render(<CrewSettingsSection />);
    // A real wait: each page reads its own routes and settles on its own; there is no one event to wait for.
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 300)); });
    expect(container.textContent?.length ?? 0).toBeGreaterThan(20);
    expect(auditA11y(container)).toEqual([]);
  }, 30_000);
});
