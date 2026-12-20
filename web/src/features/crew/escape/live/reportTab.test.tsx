import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useEffect, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { escapeReportOf } from "../../../../../mock/escapeReport";
import { useWorkspace } from "../../../../product/state/workspace";
import { useConnection } from "../../../../product/state/connection";
import { LiveEscapes } from "./LiveEscapes";
import { log, project, row, stubFetch, type Answer, type Call } from "./support";

/** The report is a third tab of the strip under the title of the log and the possible list, and the report page draws the same strip. */

const ok = (body: unknown): Answer => ({ status: 200, body });

/** The page the address names, as the app's router opens it: the three escape pages by their own addresses. */
function Routed() {
  const [hash, setHash] = useState(window.location.hash);
  useEffect(() => {
    const read = () => setHash(window.location.hash);
    window.addEventListener("hashchange", read);
    return () => window.removeEventListener("hashchange", read);
  }, []);
  const view = hash.includes("/escapes/dashboard") ? "dashboard" : hash.includes("/escapes/possible") ? "possible" : "log";
  return <LiveEscapes view={view} initial="p-app" />;
}

beforeEach(() => {
  window.location.hash = "#/settings/crew/escapes?repo=p-app";
  useConnection.setState({ crewPreview: true });
  const calls: Call[] = [];
  stubFetch(
    {
      preview: ok({ enabled: true }),
      projects: ok([project]),
      log: ok(log()),
      logConfirmed: ok(log()),
      possible: ok({ project: "p-app", as_of: 1, total: 2, rows: [row({ id: "esc-4" }), row({ id: "esc-5" })] }),
      detail: ok({}),
      decide: ok({}),
      gap: ok({}),
    },
    calls,
  );
  const rest = globalThis.fetch;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) =>
    String(input).includes("/api/crew/escapes/report")
      ? new Response(JSON.stringify(escapeReportOf("figures", 60, 1_793_984_400)), { status: 200 })
      : rest(input, init),
  );
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
});

afterEach(() => {
  vi.unstubAllGlobals();
  window.location.hash = "";
});

describe("the Report tab", () => {
  it("escape-dashboard-figures: All escapes, Possible and Report each select their own tab, and the report page is titled Escape report", async () => {
    const user = userEvent.setup();
    render(<Routed />);
    const strip = await screen.findByRole("tablist", { name: "Escape log views" });
    expect(strip).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "All escapes" })).toHaveAttribute("aria-selected", "true");

    await user.click(screen.getByRole("tab", { name: "Report" }));
    expect(await screen.findByText("Escape report", { selector: "b" })).toBeInTheDocument();
    expect(await screen.findByRole("img", { name: "Merges and confirmed escapes per week" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Report" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "All escapes" })).toHaveAttribute("aria-selected", "false");
    expect(screen.queryByText("Dashboard", { selector: "b" })).toBeNull();
    expect(screen.getByText("This device only")).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Window" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Possible" })).toBeInTheDocument();
    expect(within(screen.getByRole("tablist", { name: "Escape log views" })).queryByRole("link", { name: "Open the escape log" })).toBeNull();
    expect(screen.getAllByRole("link", { name: "Open the escape log" }).length).toBeGreaterThan(0);

    await user.click(screen.getByRole("tab", { name: /^Possible/ }));
    expect(await screen.findByText(/2 possible escapes\./)).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /^Possible/ })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "Report" })).toHaveAttribute("aria-selected", "false");

    await user.click(screen.getByRole("tab", { name: "All escapes" }));
    await waitFor(() => expect(screen.getByRole("tab", { name: "All escapes" })).toHaveAttribute("aria-selected", "true"));
    expect(screen.getAllByText("Escape log", { selector: "b" })).toHaveLength(2);
    expect(screen.queryByText("Escape report", { selector: "b" })).toBeNull();
    expect(screen.getByRole("tab", { name: /^Possible/ })).toHaveAttribute("aria-selected", "false");
  });
});
