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
  const repo = new URLSearchParams(hash.split("?")[1] ?? "").get("repo") ?? "p-app";
  return <LiveEscapes view={view} initial={repo} />;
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
    expect(screen.getAllByText("Escape log", { selector: "b" })).toHaveLength(1);
    expect(screen.queryByText("Escape report", { selector: "b" })).toBeNull();
    expect(screen.getByRole("tab", { name: /^Possible/ })).toHaveAttribute("aria-selected", "false");
  });

  it("supports keyboard Arrow/Home/End + Enter navigation across all three views while preserving the picked project (UX-648)", async () => {
    const user = userEvent.setup();
    const second = { ...project, id: "p-two", name: "second-repo" };
    const seenUrls: string[] = [];
    useWorkspace.setState({ projects: { data: [project, second], loading: false, error: null } });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string) => {
        const url = String(input);
        seenUrls.push(url);
        if (url.startsWith("/api/projects")) return new Response(JSON.stringify([project, second]), { status: 200 });
        if (url.includes("/api/crew/preview")) return new Response(JSON.stringify({ enabled: true }), { status: 200 });
        if (url.includes("/api/crew/escapes/thresholds"))
          return new Response(JSON.stringify({ report_days: 60, follow_up_days: 14, min_merges: 10, rate_multiple: 2, stored: false }), { status: 200 });
        if (url.includes("/api/crew/escapes/report"))
          return new Response(JSON.stringify(escapeReportOf("figures", 60, 1_793_984_400)), { status: 200 });
        if (url.includes("/api/crew/escapes/possible")) {
          const isTwo = url.includes("project=p-two");
          return new Response(
            JSON.stringify({ project: isTwo ? "p-two" : "p-app", as_of: 1, total: isTwo ? 5 : 2, rows: [row({ id: isTwo ? "esc-two" : "esc-4", project: isTwo ? "p-two" : "p-app" })] }),
            { status: 200 },
          );
        }
        if (url.includes("/api/crew/escapes?")) {
          const isTwo = url.includes("project=p-two");
          return new Response(JSON.stringify(log({ project: isTwo ? "p-two" : "p-app", possible: isTwo ? 5 : 2 })), { status: 200 });
        }
        return new Response(JSON.stringify({ code: "not_found", message: "No such route." }), { status: 404 });
      }),
    );

    render(<Routed />);
    await screen.findByRole("tab", { name: "Possible 2" });

    // Pick the second project via ProjectChip and verify tab links update before navigating.
    await user.click(screen.getByRole("button", { name: project.name }));
    await user.click(await screen.findByRole("menuitem", { name: second.name }));
    await screen.findByRole("tab", { name: "Possible 5" });
    expect(screen.getByRole("tab", { name: "All escapes" })).toHaveAttribute("href", "#/settings/crew/escapes?repo=p-two");
    expect(screen.getByRole("tab", { name: "Possible 5" })).toHaveAttribute("href", "#/settings/crew/escapes/possible?repo=p-two");
    expect(screen.getByRole("tab", { name: "Report" })).toHaveAttribute("href", "#/settings/crew/escapes/dashboard?repo=p-two");

    // ArrowRight to Possible does not navigate until Enter is pressed.
    const allTab = screen.getByRole("tab", { name: "All escapes" });
    allTab.focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Possible 5" })).toHaveFocus();
    expect(screen.getByRole("tab", { name: "All escapes" })).toHaveAttribute("aria-selected", "true");
    expect(window.location.hash).toBe("#/settings/crew/escapes?repo=p-app");

    await user.keyboard("{Enter}");
    expect(await screen.findByText(/5 possible escapes\./)).toBeInTheDocument();
    expect(window.location.hash).toBe("#/settings/crew/escapes/possible?repo=p-two");
    expect(screen.getByRole("button", { name: second.name })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Possible 5" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "Possible 5" }).tabIndex).toBe(0);

    // ArrowRight to Report + Enter navigates to the full report host with p-two preserved.
    screen.getByRole("tab", { name: "Possible 5" }).focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Report" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(await screen.findByText("Escape report", { selector: "b" })).toBeInTheDocument();
    expect(await screen.findByRole("img", { name: "Merges and confirmed escapes per week" })).toBeInTheDocument();
    expect(window.location.hash).toBe("#/settings/crew/escapes/dashboard?repo=p-two");
    expect(screen.getByRole("button", { name: second.name })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Report" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "Report" }).tabIndex).toBe(0);
    expect(seenUrls.some((url) => url.includes("/api/crew/escapes/report?project=p-two"))).toBe(true);

    // ArrowRight wraps from Report back to All escapes, and Enter returns to the log for p-two.
    screen.getByRole("tab", { name: "Report" }).focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "All escapes" })).toHaveFocus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/settings/crew/escapes?repo=p-two"));
    expect(await screen.findByRole("tab", { name: "All escapes" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("button", { name: second.name })).toBeInTheDocument();

    // ArrowLeft wraps from All escapes to Report, and Enter returns to the report for p-two.
    screen.getByRole("tab", { name: "All escapes" }).focus();
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByRole("tab", { name: "Report" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(await screen.findByText("Escape report", { selector: "b" })).toBeInTheDocument();
    expect(window.location.hash).toBe("#/settings/crew/escapes/dashboard?repo=p-two");
    expect(screen.getByRole("button", { name: second.name })).toBeInTheDocument();
  });
});
