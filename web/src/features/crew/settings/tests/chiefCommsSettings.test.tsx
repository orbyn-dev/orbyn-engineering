import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project } from "../../../../api/types";
import { useModelStore } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { fromWireGlobalSettings, fromWireProjectProfile, toWireGlobalSettings, toWireProjectProfile } from "../../home/crewProfileCodec";
import { DEFAULT_CHECKS } from "../../home/crewProfileModel";
import { sanitizeGlobal, sanitizeProjects } from "../../home/crewProfileSanitize";
import { buildDefaultProjectProfile, DEFAULT_CREW_GLOBAL, useCrewProfiles, useCrewProfileWrites } from "../../home/crewProfileStore";
import { CrewSettingsPage } from "../CrewSettingsPage";

const HELPER_COPY = "Keep Chief's steps in Activity and show only clear updates in chat. Engines without MCP automatically use Standard.";
const makeProject = (id: string, name: string): Project => ({
  id, name, path: `/workspace/${name}`, trusted: true, is_git: true, created_at: "2026-01-01T00:00:00Z", managed: false, scratch: false,
});

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew");
  useCrewProfileWrites.setState(new Map(), true);
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  useCrewProfiles.setState({
    global: { ...DEFAULT_CREW_GLOBAL, roles: DEFAULT_CREW_GLOBAL.roles.map((role) => ({ ...role })) },
    projects: {},
  });
  useWorkspace.setState({
    projects: { data: [makeProject("p-atlas", "Atlas")], error: null, loading: false },
    engines: { data: [], error: null, loading: false },
  });
});

describe("Chief communication settings and codec round-trip", () => {
  it("preserves and round-trips chief_comms_mode in global and project wire codecs and sanitizers", () => {
    const wireGlobal = toWireGlobalSettings({ ...DEFAULT_CREW_GLOBAL, chiefCommsMode: "tool_only" });
    expect(wireGlobal.chief_comms_mode).toBe("tool_only");
    expect(fromWireGlobalSettings(wireGlobal, DEFAULT_CREW_GLOBAL).chiefCommsMode).toBe("tool_only");
    expect(fromWireGlobalSettings({ ...wireGlobal, chief_comms_mode: undefined }, DEFAULT_CREW_GLOBAL).chiefCommsMode).toBe("standard");

    const project = { ...buildDefaultProjectProfile("p-atlas", DEFAULT_CREW_GLOBAL, "ready"), useGlobalDefaults: false, chiefCommsMode: "tool_only" as const };
    const wireProject = toWireProjectProfile(project, DEFAULT_CREW_GLOBAL);
    expect(wireProject.chief_comms_mode).toBe("tool_only");
    const decoded = fromWireProjectProfile(wireProject, DEFAULT_CREW_GLOBAL);
    expect(decoded.chiefCommsMode).toBe("tool_only");
    expect(decoded.useGlobalDefaults).toBe(false);

    const inheritedWire = toWireProjectProfile({ ...project, chiefCommsMode: null }, DEFAULT_CREW_GLOBAL);
    expect(inheritedWire.chief_comms_mode).toBeNull();
    expect(fromWireProjectProfile(inheritedWire, DEFAULT_CREW_GLOBAL).chiefCommsMode).toBeNull();

    expect(sanitizeGlobal({ chiefCommsMode: "tool_only" }, DEFAULT_CREW_GLOBAL, () => "default").chiefCommsMode).toBe("tool_only");
    const sanitizedProjects = sanitizeProjects(
      { "p-atlas": { projectId: "p-atlas", status: "ready", useGlobalDefaults: false, chiefCommsMode: "tool_only" } },
      DEFAULT_CREW_GLOBAL, DEFAULT_CHECKS, () => "default",
    );
    expect(sanitizedProjects["p-atlas"]?.chiefCommsMode).toBe("tool_only");
  });

  it("saves Global and Project Chief communication overrides, preserves across other edits, and clears back to Inherit", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);
    await waitFor(() => expect(useCrewProfiles.getState().projects["p-atlas"]).toBeDefined());
    expect(screen.getByText(HELPER_COPY)).toBeVisible();

    const commsTabs = () => within(screen.getByRole("tablist", { name: "Chief communication" }));
    expect(commsTabs().getByRole("tab", { name: "Standard" })).toHaveAttribute("aria-selected", "true");

    await user.click(commsTabs().getByRole("tab", { name: "Comms only" }));
    await waitFor(() => expect(mock.crewChannel.handle("GET", "/api/crew/settings")?.body).toMatchObject({ chief_comms_mode: "tool_only" }));

    await user.click(screen.getByRole("button", { name: "Applying settings for" }));
    await user.click(screen.getByRole("option", { name: "Atlas" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());
    expect(screen.getByText(/Inherited \(Comms only\)/)).toBeVisible();

    const projectComms = () => within(screen.getByRole("radiogroup", { name: "Chief communication" }));
    await user.click(projectComms().getByRole("radio", { name: "Standard" }));
    await user.click(screen.getByRole("switch", { name: "Enable Builder" }));
    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await screen.findByText("Atlas · Saved");
    await waitFor(() => expect(mock.crewChannel.handle("GET", "/api/crew/projects/p-atlas/profile")?.body).toMatchObject({ chief_comms_mode: "standard" }));

    await user.click(screen.getByRole("button", { name: "Inherit (Comms only)" }));
    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await screen.findByText("Atlas · Saved");
    await act(async () => {
      expect((await useCrewProfiles.getState().hydrateProject("p-atlas")).chiefCommsMode).toBeNull();
    });
  });
});
