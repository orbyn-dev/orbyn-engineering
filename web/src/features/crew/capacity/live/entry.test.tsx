import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project } from "../../../../api/types";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { SettingsPage } from "../../../settings/SettingsPage";
import { installMockFetch } from "../../../../test-support";
import { CompactCapacity } from "./CompactCapacity";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false, crewPreview: false });
  window.location.hash = "";
});
afterEach(() => {
  window.location.hash = "";
});

const crewReads = () => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes("/api/crew/capacity"));

describe("Settings › Crew › Review capacity, reached from the app", () => {
  it("does not mount a retired Review capacity row under Settings › Crew › Advanced and reads no capacity route", async () => {
    mock.reset("crew-capacity");
    useConnection.setState({ crewPreview: true });
    const user = userEvent.setup();
    render(<SettingsPage section="crew" onClose={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Advanced", description: /review capacity/i }));
    expect(screen.queryByRole("region", { name: "Review capacity" })).toBeNull();
    expect(crewReads()).toHaveLength(0);
  });

  it("the address opens the live screen on the service's own read, and Settings › Crew is the way back", async () => {
    mock.reset("crew-capacity");
    useConnection.setState({ crewPreview: true });
    window.location.hash = "#/settings/crew/capacity";
    render(<SettingsPage section="crew" onClose={() => undefined} />);
    expect(await screen.findByRole("navigation", { name: "Crew settings navigation" })).toHaveTextContent("Crew & Bots/Review capacity");
    expect(await screen.findByText("8 changes")).toBeVisible();
    expect(screen.queryByRole("region", { name: "Review capacity" })).toBeNull();
    // Nothing of Crew was written by opening it.
    expect(vi.mocked(fetch).mock.calls.filter(([url, init]) => init?.method === "POST" && String(url).includes("/api/crew")).map(([url]) => String(url))).toEqual([]);
  });

  it("with Crew Preview off, Crew & Bots stays selected but no capacity data is shown or read", async () => {
    mock.reset("crew-capacity");
    window.location.hash = "#/settings/crew/capacity";
    render(<SettingsPage section="crew" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "Crew & Bots", current: "page" })).toHaveAttribute("href", "#/settings/crew");
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.length).toBeGreaterThan(0));
    expect(screen.getByRole("navigation", { name: "Crew settings navigation" })).toHaveTextContent("Crew & Bots/Review capacity");
    expect(screen.queryByText("8 changes")).toBeNull();
    expect(crewReads()).toHaveLength(0);
  });
});

describe("the compact capacity panel", () => {
  const project = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;

  it("reads the connection flag and draws without a preview probe", async () => {
    mock.reset("crew-capacity");
    useConnection.setState({ crewPreview: true });
    useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
    render(<CompactCapacity />);
    expect(await screen.findByText("Pausing is off")).toBeVisible();
    expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/api/crew/preview"))).toBe(false);
  });

  it("draws nothing while Crew Preview is off", () => {
    const { container } = render(<CompactCapacity />);
    expect(container).toBeEmptyDOMElement();
    expect(vi.mocked(fetch)).not.toHaveBeenCalled();
  });
});
