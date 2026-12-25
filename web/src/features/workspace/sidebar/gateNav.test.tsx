import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RouteView, type PageRoute } from "../../../app/shell/routes";
import { useConnection } from "../../../product/state/connection";
import { parseRoute } from "../../../product/state/route";
import { installMockFetch } from "../../../test-support";
import { resetSkillsStore } from "../../skills/skillsStore";
import { SidebarNav } from "./SidebarChrome";

beforeEach(() => {
  resetSkillsStore();
  installMockFetch();
  useConnection.setState({ remote: false, crewPreview: false });
  window.history.replaceState(null, "", "#/");
});

afterEach(() => {
  cleanup();
  resetSkillsStore();
  vi.restoreAllMocks();
  window.history.replaceState(null, "", "#/");
});

describe("Workspace in the left rail", () => {
  it("renders Reviews inside the Tools & Apps disclosure and omits the standalone Review gate link", () => {
    const view = render(<SidebarNav route={{ name: "home" }} ledger={false} />);

    expect(screen.queryByRole("link", { name: /^Reviews/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Tools & Apps" }));
    expect(screen.getByRole("link", { name: /^Reviews/ })).toHaveAttribute("href", "#/pulls");
    expect(screen.queryByRole("link", { name: "Review gate" })).toBeNull();

    view.rerender(<SidebarNav route={{ name: "gate" }} ledger={false} />);
    expect(screen.queryByRole("link", { name: "Review gate" })).toBeNull();

    view.rerender(<SidebarNav route={{ name: "crew", tab: "review" }} ledger={false} />);
    expect(screen.queryByRole("link", { name: "Review gate" })).toBeNull();
  });

  it("highlights Reviews (not Crew or Activity) when legacy #/gate or #/review-gate deep links are parsed", () => {
    useConnection.setState({ remote: false, crewPreview: true });

    const view = render(<SidebarNav route={parseRoute("#/gate")} ledger={false} />);
    expect(screen.getByRole("link", { name: "Crew" })).not.toHaveAttribute("aria-current");
    expect(screen.queryByRole("link", { name: "Activity" })).toBeNull();
    expect(screen.getByRole("link", { name: /^Reviews/ })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByRole("link", { name: "Review gate" })).toBeNull();

    view.rerender(<SidebarNav route={parseRoute("#/review-gate")} ledger={false} />);
    expect(screen.getByRole("link", { name: "Crew" })).not.toHaveAttribute("aria-current");
    expect(screen.queryByRole("link", { name: "Activity" })).toBeNull();
    expect(screen.getByRole("link", { name: /^Reviews/ })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByRole("link", { name: "Review gate" })).toBeNull();
  });

  it("highlights Reviews for #/pulls?tab=gate and Security review for #/inspect inside Tools & Apps", () => {
    const view = render(<SidebarNav route={{ name: "pulls", tab: "gate" }} ledger={false} />);
    expect(screen.getByRole("link", { name: /^Reviews/ })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByRole("link", { name: "Review gate" })).toBeNull();

    view.rerender(<SidebarNav route={{ name: "inspect" }} ledger={false} />);
    expect(screen.getByRole("link", { name: "Security review" })).toHaveAttribute("aria-current", "page");
  });

  it("folds legacy #/gate into Reviews (#/pulls?tab=gate) when crewPreview is false without calling /api/crew/*", async () => {
    window.history.replaceState(null, "", "#/gate");
    render(<RouteView route={parseRoute("#/gate") as PageRoute} needsProject={false} onScreen={() => undefined} />);

    expect(await screen.findByRole("heading", { name: "Review gate" })).toBeVisible();
    expect(await screen.findByText("No review gate runs")).toBeVisible();
    expect(screen.getByRole("button", { name: "Open Reviews" })).toBeVisible();
    await waitFor(() => expect(window.location.hash).toBe("#/pulls?tab=gate"));
    expect(screen.getByRole("tab", { name: "Pull requests" })).toBeVisible();
    expect(screen.getByRole("tab", { name: "Review gate" })).toHaveAttribute("aria-selected", "true");

    const fetchCalls = vi.mocked(globalThis.fetch).mock.calls.map((call) => String(call[0]));
    expect(fetchCalls.some((url) => url.startsWith("/api/crew/"))).toBe(false);
  });

  it("redirects #/gate to #/crew/activity?filter=reviewer when crewPreview is true", async () => {
    useConnection.setState({ remote: false, crewPreview: true });
    window.history.replaceState(null, "", "#/gate");

    render(<RouteView route={parseRoute("#/gate") as PageRoute} needsProject={false} onScreen={() => undefined} />);

    await waitFor(() => expect(window.location.hash).toBe("#/crew/activity?filter=reviewer"));
    expect(screen.queryByRole("heading", { name: "Review gate" })).toBeNull();
  });
});
