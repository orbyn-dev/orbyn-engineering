import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import { useConnection } from "../../product/state/connection";
import { SettingsPage } from "../settings/SettingsPage";
import { installMockFetch } from "../../test-support";

/** Crew Designs v87, the `entry-crew-*` frames and the four entry rows of `settings-crew`, reached from the app behind Crew Preview. */

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false, crewPreview: true });
  window.location.hash = "";
});
afterEach(() => {
  window.location.hash = "";
});

/** Every non-GET the page sent to Crew; the Settings shell has its own reads. */
const writes = () => vi.mocked(fetch).mock.calls.filter(([url, init]) => (init?.method ?? "GET") !== "GET" && String(url).includes("/api/crew")).map(([url]) => String(url));
const reads = (part: string) => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes(part));
const open = (hash: string) => {
  window.location.hash = hash;
  return render(<SettingsPage section="crew" onClose={() => undefined} />);
};

describe("Settings › Crew: retired legacy Advanced doors and Crew Preview gating", () => {
  it("does not mount Review capacity, Escapes, Independent oracle, or Reviewer backtest rows under Settings › Crew › Advanced, and reads nothing", async () => {
    mock.reset("crew-escapes");
    const user = userEvent.setup();
    render(<SettingsPage section="crew" onClose={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Advanced", description: /Concurrency, turn limits/ }));
    expect(screen.queryByRole("region", { name: /Review capacity|Escapes|Independent oracle|Reviewer backtest/ })).toBeNull();
    expect(reads("/api/crew/escapes")).toHaveLength(0);
    expect(reads("/api/crew/oracle")).toHaveLength(0);
    expect(reads("/api/crew/backtest")).toHaveLength(0);
    expect(writes()).toEqual([]);
  });

  it("with Crew Preview off, none of the pages is there and nothing is read", async () => {
    mock.reset("crew-escapes");
    useConnection.setState({ crewPreview: false });
    open("#/settings/crew/escapes");
    expect(await screen.findByRole("link", { name: "Overview" })).toHaveAttribute("aria-current", "page");
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.length).toBeGreaterThan(0));
    expect(reads("/api/crew/escapes")).toHaveLength(0);
  });
});

describe("Settings › Crew › Escapes (entry-crew-settings-escapes-*, entry-crew-coverage-link-log)", () => {
  it("opens the live escape log by its address, with a Coverage link before the project chip for the same project", async () => {
    mock.reset("crew-escapes");
    open("#/settings/crew/escapes");
    expect((await screen.findAllByText("Escape log")).length).toBeGreaterThan(0);
    const link = await screen.findByRole("link", { name: "Coverage" });
    expect(link).toHaveAttribute("href", "#/settings/crew/capacity/coverage?repo=p-app&from=escapes");
    expect((await screen.findAllByText(/Old returnTo links stopped redirecting/)).length).toBeGreaterThan(0);
    expect(writes()).toEqual([]);
  });

  it("an escape opens its page in the app, not a preview frame, and the page is read only until a click", async () => {
    mock.reset("crew-escapes");
    const user = userEvent.setup();
    open("#/settings/crew/escapes");
    await user.click(await screen.findByRole("button", { name: /Old returnTo links stopped redirecting/ }));
    expect(window.location.hash).toBe("#/settings/crew/escapes/detail?id=esc-returnto");
    expect((await screen.findAllByText(/Old returnTo links stopped redirecting/)).length).toBeGreaterThan(0);
    expect(window.location.hash).not.toContain("preview");
    expect(writes()).toEqual([]);
  });

  it("an unreadable log draws its own error and Try again, and the Coverage link stays", async () => {
    mock.reset("crew-escapes-unreadable");
    open("#/settings/crew/escapes");
    expect(await screen.findByRole("alert")).toHaveTextContent("Can’t read escapes");
    expect(screen.getByRole("link", { name: "Coverage" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Try again" })).toBeInTheDocument();
  });
});

/** The "Settings" link that goes to `href`: the breadcrumb (K55) has a "Settings" link of its own, to the Settings home. */
async function settingsLink(href: string): Promise<HTMLElement> {
  return await waitFor(() => {
    const found = screen.getAllByRole("link", { name: "Settings" }).find((a) => a.getAttribute("href") === href);
    if (!found) throw new Error(`no Settings link to ${href}`);
    return found;
  });
}

describe("Settings › Crew › Escapes: the Settings link and the Possible tab (v87 follow-up)", () => {
  it("the log's Settings link opens the escape settings in the app, read only", async () => {
    mock.reset("crew-escapes");
    const user = userEvent.setup();
    open("#/settings/crew/escapes");
    // The breadcrumb (K55) also has a "Settings" link; the log's own link is the one that points at the escape settings.
    const link = await settingsLink("#/settings/crew/escapes/settings");
    expect(link).toHaveAttribute("href", "#/settings/crew/escapes/settings");
    await user.click(link);
    expect(window.location.hash).toBe("#/settings/crew/escapes/settings");
    expect(await screen.findByText("Crew › Escapes")).toBeVisible();
    expect(reads("/api/crew/escapes/thresholds").length).toBeGreaterThan(0);
    expect(window.location.hash).not.toContain("preview");
    expect(writes()).toEqual([]);
  });

  it("the Possible tab opens the possible list in the app, for the same project, and All escapes returns", async () => {
    mock.reset("crew-escapes");
    const user = userEvent.setup();
    open("#/settings/crew/escapes");
    await user.click(await screen.findByRole("tab", { name: "Possible 2" }));
    expect(window.location.hash).toBe("#/settings/crew/escapes/possible?repo=p-app");
    expect(await screen.findByText(/2 possible escapes\./)).toBeVisible();
    expect(screen.getByRole("tab", { name: "Possible 2" })).toHaveAttribute("aria-selected", "true");
    await user.click(screen.getByRole("tab", { name: "All escapes" }));
    expect(window.location.hash).toBe("#/settings/crew/escapes?repo=p-app");
    expect(await screen.findByRole("tab", { name: "All escapes" })).toHaveAttribute("aria-selected", "true");
    expect(writes()).toEqual([]);
  });

  it("an unreadable log says can’t read on the tab, never 0", async () => {
    mock.reset("crew-escapes-unreadable");
    open("#/settings/crew/escapes");
    expect(await screen.findByRole("tab", { name: "Possible can’t read" })).toBeVisible();
    expect(screen.queryByRole("tab", { name: /Possible 0/ })).toBeNull();
  });
});

describe("Settings › Crew › Review coverage: the way back (entry-crew-coverage-back-*)", () => {
  it("opened from the Review capacity sheet, offers Back to Review capacity, which returns to that sheet for the project", async () => {
    mock.reset("crew-capacity");
    const user = userEvent.setup();
    open("#/settings/crew/capacity");
    await user.click(await screen.findByRole("link", { name: "Coverage" }));
    expect(window.location.hash).toBe("#/settings/crew/capacity/coverage?repo=p-app&from=capacity");
    const back = await screen.findByRole("link", { name: "Back to Review capacity" });
    expect(back).toHaveAttribute("href", "#/settings/crew/capacity?repo=p-app");
    expect(screen.queryByRole("link", { name: "Back to escapes" })).toBeNull();
    await user.click(back);
    expect(await screen.findByText("Recorded at merge")).toBeVisible();
    expect(writes()).toEqual([]);
  });

  it("opened from the escape log, offers Back to escapes, which returns to the log for the project", async () => {
    mock.reset("crew-escapes");
    const user = userEvent.setup();
    open("#/settings/crew/escapes");
    await user.click(await screen.findByRole("link", { name: "Coverage" }));
    expect(window.location.hash).toBe("#/settings/crew/capacity/coverage?repo=p-app&from=escapes");
    const back = await screen.findByRole("link", { name: "Back to escapes" });
    expect(back).toHaveAttribute("href", "#/settings/crew/escapes?repo=p-app");
    expect(screen.queryByRole("link", { name: "Back to Review capacity" })).toBeNull();
    await user.click(back);
    expect(await screen.findByRole("tab", { name: "All escapes" })).toHaveAttribute("aria-selected", "true");
    expect(writes()).toEqual([]);
  });

  it("draws no way back when the address names no origin, or one it doesn’t know, and never guesses from history", async () => {
    mock.reset("crew-capacity");
    window.history.pushState(null, "", "#/settings/crew/capacity");
    open("#/settings/crew/capacity/coverage?repo=p-app");
    expect(await screen.findByText("Review coverage")).toBeVisible();
    expect(screen.queryByRole("link", { name: /^Back to/ })).toBeNull();
    cleanup();
    open("#/settings/crew/capacity/coverage?repo=p-app&from=somewhere");
    expect(await screen.findByText("Review coverage")).toBeVisible();
    expect(screen.queryByRole("link", { name: /^Back to/ })).toBeNull();
  });

  it("the way back is the first thing on the page, above the title", async () => {
    mock.reset("crew-capacity");
    open("#/settings/crew/capacity/coverage?repo=p-app&from=capacity");
    const back = await screen.findByRole("link", { name: "Back to Review capacity" });
    const title = screen.getByText("Review coverage");
    expect(back.compareDocumentPosition(title) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});

describe("Settings › Crew › Review capacity › Coverage (entry-crew-coverage-link-capacity)", () => {
  it("the Review coverage row has a Coverage link beside its value that opens the coverage map for the project", async () => {
    mock.reset("crew-capacity");
    const user = userEvent.setup();
    open("#/settings/crew/capacity");
    expect(await screen.findByText("Recorded at merge")).toBeVisible();
    const link = screen.getByRole("link", { name: "Coverage" });
    expect(link).toHaveAttribute("href", "#/settings/crew/capacity/coverage?repo=p-app&from=capacity");
    await user.click(link);
    expect(await screen.findByText("Review coverage")).toBeVisible();
    expect(reads("/api/crew/capacity/coverage").length).toBeGreaterThan(0);
    expect(writes()).toEqual([]);
  });

  it("the coverage map opens by its own address for the project named, and falls back to the first one", async () => {
    mock.reset("crew-capacity");
    open("#/settings/crew/capacity/coverage?repo=not-a-project");
    expect(await screen.findByText("Review coverage")).toBeVisible();
    expect(reads("project=p-app").length).toBeGreaterThan(0);
  });
});

describe("Settings › Crew: retired dead sub-pages", () => {
  it.each(["oracle", "oracle/report", "backtest", "backtest/estimate", "backtest/report?id=run-4n"])(
    "lands %s on Settings › Crew with the unavailable note and reads nothing",
    async (path) => {
      mock.reset("crew");
      const view = open(`#/settings/crew/${path}`);
      expect(await screen.findByText(/This Crew page is unavailable/)).toBeVisible();
      expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Crew");
      expect(reads("/api/crew/oracle")).toHaveLength(0);
      expect(reads("/api/crew/backtest")).toHaveLength(0);
      expect(writes()).toEqual([]);
      view.unmount();
    },
  );
});
