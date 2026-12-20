import { render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi, Scenario } from "../../../mock/api";
import { App } from "../../app/App";
import { useConnection } from "../../product/state/connection";
import { installMockFetch } from "../../test-support";
import { WATCH_FRAMES } from "./autopilot/approvals/watchNames";
import { BACKTEST_LIVE_FRAMES } from "./backtest/live/screens";
import { CAPACITY_LIVE_FRAMES } from "./capacity/live/names";
import { ESCAPE_LIVE_FRAMES } from "./escape/live/screens";
import { FRAME_LOAD_TIMEOUT } from "./shared/test-support";

interface LiveFrame {
  id: string;
  route: string;
  scenario: Scenario;
}

const escapeFrames: Record<(typeof ESCAPE_LIVE_FRAMES)[number], { route: string; scenario: Scenario }> = {
  "escape-log": { route: "#/preview/crew/escape-log", scenario: "crew-escapes" },
  "escape-narrow-window": { route: "#/preview/crew/escape-narrow-window", scenario: "crew-escapes" },
  "escape-narrow-panel": { route: "#/preview/crew/escape-narrow-panel", scenario: "crew-escapes" },
  "escape-empty": { route: "#/preview/crew/escape-empty", scenario: "crew-escapes-empty" },
  "escape-low-sample": { route: "#/preview/crew/escape-low-sample", scenario: "crew-escapes-low" },
  "escape-error": { route: "#/preview/crew/escape-error", scenario: "crew-escapes-unreadable" },
  "escape-possible": { route: "#/preview/crew/escape-possible", scenario: "crew-escapes" },
  "escape-dashboard": { route: "#/preview/crew/escape-dashboard", scenario: "crew-escapes" },
  "escape-detail": { route: "#/preview/crew/escape-detail?id=esc-returnto", scenario: "crew-escapes" },
  "escape-detail-tooling": { route: "#/preview/crew/escape-detail?id=esc-next", scenario: "crew-escapes" },
  "escape-confirmed": { route: "#/preview/crew/escape-confirmed?id=esc-session", scenario: "crew-escapes" },
  "escape-dismissed": { route: "#/preview/crew/escape-dismissed?id=esc-docs", scenario: "crew-escapes" },
  "escape-gap": { route: "#/preview/crew/escape-gap?id=esc-session", scenario: "crew-escapes" },
  "escape-check-proposed": { route: "#/preview/crew/escape-check-proposed?id=esc-proposed", scenario: "crew-escapes-checks" },
  "escape-check-writing": { route: "#/preview/crew/escape-check-writing?id=esc-writing", scenario: "crew-escapes-checks" },
  "escape-check-approve": { route: "#/preview/crew/escape-check-approve?id=esc-proof", scenario: "crew-escapes-checks" },
  "escape-check-proven": { route: "#/preview/crew/escape-check-proven?id=esc-proven", scenario: "crew-escapes-checks" },
  "escape-check-invalid": { route: "#/preview/crew/escape-check-invalid?id=esc-session", scenario: "crew-escapes-checks" },
  "escape-check-retry": { route: "#/preview/crew/escape-check-retry?id=esc-session", scenario: "crew-escapes-checks" },
  "escape-check-withdraw": { route: "#/preview/crew/escape-check-withdraw?id=esc-proven", scenario: "crew-escapes-checks" },
  "escape-check-withdrawn": { route: "#/preview/crew/escape-check-withdrawn?id=esc-withdrawn", scenario: "crew-escapes-checks" },
  "escape-limit": { route: "#/preview/crew/escape-limit", scenario: "crew-escapes-limit" },
  "escape-settings": { route: "#/preview/crew/escape-settings", scenario: "crew-escapes" },
  "escape-route-counts": { route: "#/preview/crew/escape-route-counts?area=web/auth", scenario: "crew-escapes" },
  "escape-route-shifted": { route: "#/preview/crew/escape-route-shifted?area=web/app", scenario: "crew-escapes" },
};

const LIVE_FRAME_CASES: LiveFrame[] = [
  ...(Object.entries(escapeFrames) as [string, { route: string; scenario: Scenario }][]).map(([id, one]) => ({ id, ...one })),
  { id: "capacity-live-settings", route: "#/preview/crew/capacity-live-settings", scenario: "crew-capacity" },
  { id: "capacity-live-coverage", route: "#/preview/crew/capacity-live-coverage", scenario: "crew-capacity" },
  { id: "backtest-estimate", route: "#/preview/crew/backtest-estimate", scenario: "crew-backtest" },
  { id: "backtest-report", route: "#/preview/crew/backtest-report?id=run-4n", scenario: "crew-backtest-report" },
  { id: "backtest-stopped", route: "#/preview/crew/backtest-stopped?id=run-stopped", scenario: "crew-backtest-stopped" },
  { id: "watch-history", route: "#/preview/crew/watch-history", scenario: "crew-background-watch-failing" },
  { id: "watch-could-not-start-reasons", route: "#/preview/crew/watch-could-not-start-reasons", scenario: "crew-background-watch-refused" },
];

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ crewPreview: false });
});

const previewProbes = () =>
  vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes("/api/crew/preview"));

function open(frame: LiveFrame) {
  mock.reset(frame.scenario);
  window.location.hash = frame.route;
  return render(<App />);
}

async function expectLiveFrame(container: HTMLElement) {
  await waitFor(() => expect(container.querySelector(".cx-frame.cx-live")).not.toBeNull(), { timeout: FRAME_LOAD_TIMEOUT });
}

describe("live Crew preview frames opened by hash", () => {
  it("covers every live preview frame that reads the connection flag", () => {
    const affected = [...ESCAPE_LIVE_FRAMES, ...CAPACITY_LIVE_FRAMES, ...BACKTEST_LIVE_FRAMES, ...WATCH_FRAMES];
    expect(new Set(LIVE_FRAME_CASES.map((one) => one.id))).toEqual(new Set(affected));
  });

  it("sets Crew Preview on the connection for a preview frame and clears it on unmount", async () => {
    const frame = LIVE_FRAME_CASES.find((one) => one.id === "escape-route-counts")!;
    const { container, unmount } = open(frame);
    await waitFor(() => expect(screen.getByText(/Escape counts in web\/auth/)).toBeVisible(), { timeout: FRAME_LOAD_TIMEOUT });
    expect(useConnection.getState().crewPreview).toBe(true);
    expect(previewProbes()).toHaveLength(0);
    expect(container.querySelector(".cx-frame.cx-live")).not.toBeNull();
    unmount();
    expect(useConnection.getState().crewPreview).toBe(false);
  });

  it.each(LIVE_FRAME_CASES)("$id draws through the preview route without a preview probe", async (frame) => {
    const { container } = open(frame);
    await expectLiveFrame(container);
    expect(useConnection.getState().crewPreview).toBe(true);
    expect(previewProbes()).toHaveLength(0);
  });

  it("opens the shifted route-counts card through the preview route", async () => {
    const frame = LIVE_FRAME_CASES.find((one) => one.id === "escape-route-shifted")!;
    const { container } = open(frame);
    await waitFor(() => expect(screen.getByText(/Escape counts in web\/app/)).toBeVisible(), { timeout: FRAME_LOAD_TIMEOUT });
    expect(container.querySelector(".cx-frame.cx-live")).not.toBeNull();
    expect(previewProbes()).toHaveLength(0);
  });

  it("opens the watch history and refused-start frames through the preview route", async () => {
    for (const id of WATCH_FRAMES) {
      const frame = LIVE_FRAME_CASES.find((one) => one.id === id)!;
      const { container, unmount } = open(frame);
      expect(await screen.findByRole("table", { name: "Watch changes" }, { timeout: FRAME_LOAD_TIMEOUT })).toBeVisible();
      expect(container.querySelector(".cx-frame.cx-live")).not.toBeNull();
      expect(previewProbes()).toHaveLength(0);
      unmount();
    }
  });
});
