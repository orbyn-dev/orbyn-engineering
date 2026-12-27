import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project } from "../../../../api/types";
import { useModelStore } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { toWireProjectProfile } from "../../home/crewProfileCodec";
import { buildDefaultProjectProfile, DEFAULT_CREW_GLOBAL, useCrewProfiles, useCrewProfileWrites } from "../../home/crewProfileStore";
import { auditA11y } from "../../shared/a11yAudit.test-support";
import { CrewSettingsPage } from "../CrewSettingsPage";

const makeProject = (id: string, name: string): Project => ({
  id,
  name,
  path: `/workspace/${name}`,
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
});

const preferenceWrites = () =>
  vi.mocked(fetch).mock.calls.filter(([url, init]) => String(url) === "/api/settings/preferences" && init?.method === "PUT");

const lessonsWrites = () =>
  vi.mocked(fetch).mock.calls.filter(([url, init]) => String(url) === "/api/crew/lessons/settings" && init?.method === "PUT");

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew-lessons");
  useCrewProfileWrites.setState(new Map(), true);
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  useCrewProfiles.setState({
    global: {
      ...DEFAULT_CREW_GLOBAL,
      roles: DEFAULT_CREW_GLOBAL.roles.map((role) => ({ ...role })),
    },
    projects: {},
  });
  useWorkspace.setState({
    projects: {
      data: [makeProject("p-app", "orbyn-app"), makeProject("p-web", "orbyn-web")],
      error: null,
      loading: false,
    },
    engines: { data: [], error: null, loading: false },
  });
});

describe("Settings › Crew › Advanced limits, lessons toggle, and scope separation", () => {
  it("saves Crew turn budget, recovers from 409 via Reload with fresh revision, and offers Retry on non-409 failures", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);
    await user.click(screen.getByRole("button", { name: "Advanced" }));

    const field = await screen.findByLabelText("Crew turn budget");
    await waitFor(() => expect(field).toBeEnabled());
    expect(field).toHaveValue(0);
    await user.clear(field);
    await user.type(field, "15");
    await user.tab();

    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    const body = JSON.parse(String(preferenceWrites()[0]?.[1]?.body)) as {
      scope: Record<string, unknown>;
      if_match: Record<string, string>;
      edits: { crew_turn_budget: { op: string; value: number } };
    };
    expect(body.scope).toEqual({});
    expect(body.if_match.crew_turn_budget).toEqual(expect.any(String));
    expect(body.edits.crew_turn_budget).toEqual({ op: "set", value: 15 });

    // Simulate another writer advancing the revision on the server before our next save.
    const current = mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["crew_turn_budget"] });
    const currentBody = current.body as { catalog: { version: string }; rows: { key: string; revision: string }[] };
    const serverRow = currentBody.rows.find((row) => row.key === "crew_turn_budget")!;
    mock.handle("PUT", "/api/settings/preferences", {
      scope: {},
      membership_version: currentBody.catalog.version,
      if_match: { crew_turn_budget: serverRow.revision },
      edits: { crew_turn_budget: { op: "set", value: 30 } },
    });

    await user.clear(field);
    await user.type(field, "99");
    await user.tab();

    const conflict = await screen.findByRole("alert");
    expect(within(conflict).queryByRole("button", { name: "Retry" })).toBeNull();
    expect(field).toHaveValue(99);
    await user.click(within(conflict).getByRole("button", { name: "Reload" }));

    await waitFor(() => expect(field).toHaveValue(30));
    expect(screen.queryByRole("alert")).toBeNull();

    // Subsequent save uses the reloaded revision and succeeds.
    await user.clear(field);
    await user.type(field, "42");
    await user.tab();
    await waitFor(() => expect(screen.getByText("Saved")).toBeVisible());

    // Transient 503 failure offers Retry (not Reload) and succeeds on retry.
    await user.clear(field);
    await user.type(field, "50");
    mock.fail("/api/settings/preferences", 1, 503, "unavailable", "Service temporarily unavailable.");
    await user.tab();
    const transient = await screen.findByRole("alert");
    expect(transient).toHaveTextContent("Service temporarily unavailable.");
    expect(within(transient).queryByRole("button", { name: "Reload" })).toBeNull();
    await user.click(within(transient).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(screen.getByText("Saved")).toBeVisible();
  });

  it("validates and saves Free disk space Crew needs (1–500 GB) and reloads cleanly on 409 conflict", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);
    await user.click(screen.getByRole("button", { name: "Advanced" }));

    const field = await screen.findByRole("spinbutton", { name: "Free disk space Crew needs" });
    await waitFor(() => expect(field).toBeEnabled());
    const save = screen.getByRole("button", { name: "Save" });
    expect(field).toHaveValue(5);
    expect(save).toBeDisabled();

    for (const invalid of ["", "0", "1.5", "501"]) {
      fireEvent.change(field, { target: { value: invalid } });
      expect(save).toBeDisabled();
      expect(field).toBeInvalid();
    }
    expect(preferenceWrites()).toHaveLength(0);

    fireEvent.change(field, { target: { value: "25" } });
    expect(save).toBeEnabled();
    await user.click(save);
    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    const body = JSON.parse(String(preferenceWrites()[0]?.[1]?.body)) as {
      scope: Record<string, unknown>;
      if_match: Record<string, string>;
      edits: { crew_min_free_gb: { op: string; value: number } };
    };
    expect(body.scope).toEqual({});
    expect(body.if_match.crew_min_free_gb).toEqual(expect.any(String));
    expect(body.edits.crew_min_free_gb).toEqual({ op: "set", value: 25 });

    fireEvent.change(field, { target: { value: "40" } });
    mock.fail("/api/settings/preferences", 1, 409, "settings_conflict", "Disk setting changed.");
    await user.click(save);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Disk setting changed.");
    expect(field).toHaveValue(40);
    await user.click(within(alert).getByRole("button", { name: "Reload" }));
    await waitFor(() => expect(field).toHaveValue(25));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("toggles Use lessons in project scope via PUT /api/crew/lessons/settings", async () => {
    const user = userEvent.setup();
    const { container } = render(<CrewSettingsPage />);
    await user.click(screen.getByRole("button", { name: "Applying settings for" }));
    await user.click(screen.getByRole("option", { name: "orbyn-app" }));
    await user.click(screen.getByRole("button", { name: "Advanced" }));

    const toggle = await screen.findByRole("switch", { name: "Use lessons in orbyn-app" });
    await waitFor(() => expect(toggle).toBeEnabled());
    expect(toggle).toBeChecked();

    await user.click(toggle);
    await waitFor(() => expect(lessonsWrites()).toHaveLength(1));
    expect(JSON.parse(String(lessonsWrites()[0]?.[1]?.body))).toEqual({ repo: "p-app", use_lessons: false });
    await waitFor(() => expect(toggle).not.toBeChecked());
    expect(auditA11y(container)).toEqual([]);
  });

  it("separates Global preferences visually from project-scoped Crew settings", async () => {
    render(<CrewSettingsPage />);
    const globalRegion = screen.getByRole("region", { name: "Global preferences" });
    expect(within(globalRegion).getByText("Applies across all projects on this device.")).toBeVisible();
    expect(within(globalRegion).getByRole("switch", { name: "Auto-setup new projects" })).toBeVisible();
    expect(within(globalRegion).getByRole("tablist", { name: "Bot face animations" })).toBeVisible();
    expect(within(globalRegion).getByRole("radiogroup", { name: "Bot face style" })).toBeVisible();
    expect(within(globalRegion).getByRole("region", { name: "Device notifications" })).toBeVisible();

    expect(within(globalRegion).queryByRole("tablist", { name: "Default mode for new threads" })).toBeNull();
    expect(within(globalRegion).queryByRole("table", { name: "Default team template" })).toBeNull();
  });

  it("renders collapsed Per-project teams summary with 1-click Chief of Staff setup, expands all statuses, and supports scope jump", async () => {
    const user = userEvent.setup();
    const customProfile = buildDefaultProjectProfile("p-app", DEFAULT_CREW_GLOBAL, "ready");
    customProfile.useGlobalDefaults = false;
    customProfile.maxParallelBots = 5;
    const globalProfile = buildDefaultProjectProfile("p-global", DEFAULT_CREW_GLOBAL, "ready");
    globalProfile.useGlobalDefaults = true;
    const staleProfile = buildDefaultProjectProfile("p-stale", DEFAULT_CREW_GLOBAL, "stale");
    staleProfile.useGlobalDefaults = false;

    mock.crewChannel.handle("PUT", "/api/crew/projects/p-app/profile", toWireProjectProfile(customProfile, DEFAULT_CREW_GLOBAL));
    mock.crewChannel.handle("PUT", "/api/crew/projects/p-global/profile", toWireProjectProfile(globalProfile, DEFAULT_CREW_GLOBAL));
    mock.crewChannel.handle("PUT", "/api/crew/projects/p-stale/profile", {
      ...toWireProjectProfile(staleProfile, DEFAULT_CREW_GLOBAL),
      state: "stale",
    });

    useWorkspace.setState({
      projects: {
        data: [
          makeProject("p-app", "orbyn-app"),
          makeProject("p-global", "orbyn-global"),
          makeProject("p-stale", "orbyn-stale"),
          makeProject("p-web", "orbyn-web"),
        ],
        error: null,
        loading: false,
      },
    });
    useCrewProfiles.setState({
      projects: { "p-app": customProfile, "p-global": globalProfile, "p-stale": staleProfile },
    });

    render(<CrewSettingsPage />);

    const projectsRegion = screen.getByRole("region", { name: "Per-project teams" });
    const toggle = within(projectsRegion).getByRole("button", { name: /Per-project teams/ });
    await waitFor(() => expect(toggle).toBeEnabled());
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(within(projectsRegion).getByRole("link", { name: "Set up orbyn-web" })).toHaveAttribute(
      "href",
      "#/crew/setup?project=p-web",
    );

    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Custom team · 4 bots · Isolated")).toBeVisible();
    expect(screen.getByRole("link", { name: "Edit team for orbyn-app" })).toHaveAttribute("href", "#/crew/setup?project=p-app");
    expect(screen.getByText("Using global defaults · 4 bots")).toBeVisible();
    expect(screen.getByRole("link", { name: "Customize for orbyn-global" })).toHaveAttribute("href", "#/crew/setup?project=p-global");
    expect(screen.getByText("Needs re-check")).toBeVisible();
    expect(screen.getByRole("link", { name: "Re-scan for orbyn-stale" })).toHaveAttribute("href", "#/crew/setup?project=p-stale");
    expect(screen.getByText("Not set up yet")).toBeVisible();

    const selectBtn = within(projectsRegion).getByRole("button", { name: "Select orbyn-app to edit overrides" });
    expect(selectBtn).toHaveTextContent("Select");
    await user.click(selectBtn);
    expect(screen.getByRole("button", { name: "Applying settings for" })).toHaveTextContent("orbyn-app");
  });
});
