import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { AppUpdateStatus } from "../../../generated/AppUpdateStatus";
import type { ReleaseChannel } from "../../../generated/ReleaseChannel";
import type { UpdateTrack } from "../../../generated/UpdateTrack";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { holdFetch, wireWrites } from "../../../wire.test-support";
import { auditA11y } from "../../crew/shared/a11yAudit.test-support";
import { MaintenanceSection } from "./Maintenance";

let mock: MockApi;

type AppUpdate = Omit<Partial<AppUpdateStatus>, "downloaded" | "total" | "failed_phase"> & {
  downloaded?: number;
  total?: number;
  failed_phase?: AppUpdateStatus["failed_phase"] | null;
};

async function setApp(extra: AppUpdate = {}, channel?: ReleaseChannel) {
  if (channel) mock.patchInfo({ channel });
  const app = {
    current: "0.42.1",
    latest: null,
    notes: null,
    mode: "desktop",
    can_apply: false,
    blocked_reason: null,
    unconfigured: false,
    ...extra,
  };
  mock.patchUpdates({ checked_at: new Date().toISOString(), app: app as unknown as AppUpdateStatus });
  await useWorkspace.getState().refreshUpdates();
}

function trackWrites(): UpdateTrack[] {
  return wireWrites()
    .filter((call) => call.method === "PUT" && call.path === "/api/settings")
    .map((call) => (call.body as { update_track?: UpdateTrack }).update_track)
    .filter((track): track is UpdateTrack => Boolean(track));
}

beforeEach(async () => {
  mock = installMockFetch();
  mock.reset("empty");
  useConnection.setState({ offline: false });
  await setApp({ available_tracks: ["stable", "beta", "nightly"] }, "stable");
});

afterEach(() => {
  useConnection.setState({ offline: false });
});

describe("update-tracks-switch", () => {
  it("asks once before switching from Stable to Nightly, shows the Current pill, and provides one-click Back to Stable", async () => {
    const user = userEvent.setup();
    const { container } = render(<MaintenanceSection />);

    const tracks = await screen.findByRole("radiogroup", { name: "Update track" });
    const stable = within(tracks).getByRole("radio", { name: /^Stable/ });
    const beta = within(tracks).getByRole("radio", { name: /Beta/ });
    const nightly = within(tracks).getByRole("radio", { name: /Nightly/ });

    expect(stable).toBeChecked();
    expect(within(stable).getByText("Current")).toBeVisible();
    expect(beta).not.toBeChecked();
    expect(beta).not.toHaveAttribute("aria-disabled", "true");
    expect(nightly).not.toBeChecked();
    expect(nightly).not.toHaveAttribute("aria-disabled", "true");
    expect(auditA11y(container)).toEqual([]);

    await user.click(nightly);
    const confirm = await screen.findByRole("dialog", { name: "Switch to Nightly?" });
    expect(within(confirm).getByText(/Less tested and may break; threads and settings stay\./)).toBeVisible();
    await waitFor(() => expect(within(confirm).getByRole("button", { name: "Cancel" })).toHaveFocus());
    expect(trackWrites()).toEqual([]);

    await user.click(within(confirm).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(stable).toBeChecked();

    await user.click(nightly);
    const confirmAgain = await screen.findByRole("dialog", { name: "Switch to Nightly?" });
    await user.click(within(confirmAgain).getByRole("button", { name: "Switch to Nightly" }));

    await waitFor(() => expect(trackWrites()).toEqual(["nightly"]));
    await waitFor(() => expect(nightly).toBeChecked());
    expect(within(nightly).getByText("Current")).toBeVisible();
    expect(screen.getByText("0.42.1 Nightly · up to date")).toBeVisible();
    expect(screen.getByText("On Nightly. Checks daily.")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Back to Stable" }));
    await waitFor(() => expect(trackWrites()).toEqual(["nightly", "stable"]));
    await waitFor(() => expect(stable).toBeChecked());
    expect(within(stable).getByText("Current")).toBeVisible();
  });

  it("supports switching to Beta with confirmation and Back to Stable", async () => {
    const user = userEvent.setup();
    render(<MaintenanceSection />);

    const tracks = await screen.findByRole("radiogroup", { name: "Update track" });
    await user.click(within(tracks).getByRole("radio", { name: /Beta/ }));

    const confirm = await screen.findByRole("dialog", { name: "Switch to Beta?" });
    expect(within(confirm).getByText(/Early previews before Stable; threads and settings stay\./)).toBeVisible();
    await user.click(within(confirm).getByRole("button", { name: "Switch to Beta" }));

    await waitFor(() => expect(trackWrites()).toEqual(["beta"]));
    await waitFor(() => expect(within(tracks).getByRole("radio", { name: /Beta/ })).toBeChecked());
    expect(screen.getByText("On Beta. Checks automatically.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Back to Stable" })).toBeEnabled();
  });

  it("shows Running on Nightly and Check now after switching back to Stable while running Nightly", async () => {
    await setApp({ available_tracks: ["stable", "nightly"], track: "nightly" }, "nightly");
    const user = userEvent.setup();
    render(<MaintenanceSection />);

    const tracks = await screen.findByRole("radiogroup", { name: "Update track" });
    const stable = within(tracks).getByRole("radio", { name: /^Stable/ });
    const nightly = within(tracks).getByRole("radio", { name: /Nightly/ });
    expect(nightly).toBeChecked();

    await user.click(await screen.findByRole("button", { name: "Back to Stable" }));
    await waitFor(() => expect(stable).toBeChecked());
    expect(within(nightly).getByText("Running")).toBeVisible();
    expect(screen.getByText("Stable will be installed on the next check. Nightly keeps working until then.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Check now" })).toBeEnabled();
  });

  it("keeps the dialog open with an alert and preserves the active track when saving fails", async () => {
    const user = userEvent.setup();
    render(<MaintenanceSection />);

    const tracks = await screen.findByRole("radiogroup", { name: "Update track" });
    const stable = within(tracks).getByRole("radio", { name: /^Stable/ });
    await user.click(within(tracks).getByRole("radio", { name: /Nightly/ }));

    mock.fail("/api/settings", 1, 500, "internal", "Could not save settings.", "PUT");
    const confirm = await screen.findByRole("dialog", { name: "Switch to Nightly?" });
    await user.click(within(confirm).getByRole("button", { name: "Switch to Nightly" }));

    expect(await within(confirm).findByRole("alert")).toHaveTextContent("Could not save settings.");
    expect(stable).toBeChecked();
  });

  it("shows an error banner when Back to Stable fails and disables switching while offline or in flight", async () => {
    const user = userEvent.setup();
    render(<MaintenanceSection />);

    const tracks = await screen.findByRole("radiogroup", { name: "Update track" });
    await user.click(within(tracks).getByRole("radio", { name: /Nightly/ }));
    const confirm = await screen.findByRole("dialog", { name: "Switch to Nightly?" });
    await user.click(within(confirm).getByRole("button", { name: "Switch to Nightly" }));
    await waitFor(() => expect(within(tracks).getByRole("radio", { name: /Nightly/ })).toBeChecked());

    const slow = holdFetch("PUT", "/api/settings");
    await user.click(screen.getByRole("button", { name: "Back to Stable" }));
    await waitFor(() => expect(tracks).toHaveAttribute("aria-busy", "true"));
    expect(screen.getByRole("button", { name: "Back to Stable" })).toBeDisabled();
    slow.release();
    await waitFor(() => expect(within(tracks).getByRole("radio", { name: /^Stable/ })).toBeChecked());

    await user.click(within(tracks).getByRole("radio", { name: /Nightly/ }));
    await user.click(within(await screen.findByRole("dialog", { name: "Switch to Nightly?" })).getByRole("button", { name: "Switch to Nightly" }));
    await waitFor(() => expect(within(tracks).getByRole("radio", { name: /Nightly/ })).toBeChecked());

    mock.fail("/api/settings", 1, 500, "internal", "Disk full.", "PUT");
    await user.click(screen.getByRole("button", { name: "Back to Stable" }));
    expect((await screen.findByText(/Couldn’t switch update track\. Disk full\./)).closest("[role=alert]")).toBeVisible();
    expect(within(tracks).getByRole("radio", { name: /Nightly/ })).toBeChecked();

    useConnection.setState({ offline: true });
    await waitFor(() => expect(screen.getByRole("button", { name: "Back to Stable" })).toBeDisabled());
    expect(within(tracks).getByRole("radio", { name: /^Stable/ })).toHaveAttribute("aria-disabled", "true");
  });

  it("supports keyboard navigation and Enter/Space selection across enabled tracks", async () => {
    const user = userEvent.setup();
    render(<MaintenanceSection />);

    const tracks = await screen.findByRole("radiogroup", { name: "Update track" });
    const stable = within(tracks).getByRole("radio", { name: /^Stable/ });
    const beta = within(tracks).getByRole("radio", { name: /Beta/ });
    const nightly = within(tracks).getByRole("radio", { name: /Nightly/ });

    stable.focus();
    await user.keyboard("{ArrowDown}");
    expect(beta).toHaveFocus();
    await user.keyboard("{ArrowRight}");
    expect(nightly).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("dialog", { name: "Switch to Nightly?" })).toBeVisible();
  });
  it("dims Stable and Nightly and blocks every switch when this build has no update channel", async () => {
    await setApp({ unconfigured: true, blocked_reason: "This build has no update channel.", latest: null, can_apply: false, phase: "idle", available_tracks: ["stable", "beta", "nightly"], track: "nightly" }, "stable");
    const user = userEvent.setup();
    const { container } = render(<MaintenanceSection />);

    const tracks = await screen.findByRole("radiogroup", { name: "Update track" });
    expect(tracks).toHaveAttribute("data-update-track", "unavailable");
    const stable = within(tracks).getByRole("radio", { name: /^Stable/ });
    const nightly = within(tracks).getByRole("radio", { name: /Nightly/ });
    expect(within(tracks).queryByRole("radio", { name: /Beta/ })).toBeNull();
    // Stable stays the Current track, but both tracks are dimmed/disabled and no switch can start.
    expect(stable).toBeChecked();
    expect(stable).toHaveTextContent("Current");
    expect(stable).toHaveAttribute("data-track", "stable");
    expect(stable).toHaveAttribute("aria-disabled", "true");
    expect(stable).toHaveClass("off");
    expect(stable).toHaveAttribute("tabindex", "-1");
    expect(nightly).not.toBeChecked();
    expect(nightly).toHaveAttribute("data-track", "nightly");
    expect(nightly).toHaveAttribute("aria-disabled", "true");
    expect(nightly).toHaveClass("off");
    expect(nightly).toHaveAttribute("tabindex", "-1");
    expect(within(tracks).queryByText(/Planned/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Back to Stable" })).toBeNull();
    expect(screen.queryByText(/Stable will be installed/)).toBeNull();

    await user.click(nightly);
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(stable).toBeChecked();
    expect(trackWrites()).toEqual([]);

    const background = screen.getByRole("switch", { name: "Background checks" });
    expect(background).toBeChecked();
    expect(background).toBeDisabled();
    expect(screen.getByText("On; with no update channel no check runs and no update is offered.")).toBeVisible();
    expect(auditA11y(container)).toEqual([]);
  });


it("s-x-maint-updates-unavailable: packaged no-channel builds (R32 unconfigured and R31 legacy error) render the no-channel state, never up to date", async () => {
  for (const scenario of ["update-unavailable", "update-unavailable-legacy"] as const) {
    mock.reset(scenario);
    await useWorkspace.getState().refreshUpdates();
    // The fixture covers both API shapes: R32 unconfigured:true + blocked_reason, and the R31
    // packaged shape (unconfigured:false + blocked "Orbyn is up to date.") with the exact error.
    expect(mock.updates.error).toBe("This build has no update channel.");
    expect(mock.updates.app).toMatchObject({ current: "0.1.0", latest: null, can_apply: false, phase: "idle" });
    expect(mock.updates.app.unconfigured).toBe(scenario === "update-unavailable");
    expect(mock.updates.app.blocked_reason).toBe(scenario === "update-unavailable" ? "This build has no update channel." : "Orbyn is up to date.");
    expect(mock.updates.engines.map((engine) => engine.latest)).toEqual([null, null]);
    expect(mock.updates.library.behind).toBe(0);

    const view = render(<MaintenanceSection />);
    const group = (await screen.findByRole("heading", { name: "App updates" })).closest("section") as HTMLElement;
    expect(group).toHaveAttribute("data-update-state", "unavailable");
    expect(await within(group).findByText("Updates aren't set up for this build.")).toBeVisible();
    expect(within(group).getAllByText("App updates")).toHaveLength(2);
    expect(within(group).getByText("This build has no update channel.")).toBeVisible();
    expect(within(group).getByText("0.1.0 · not checked yet")).toBeVisible();
    const check = within(group).getByRole("button", { name: "Check for updates" });
    expect(check).toBeVisible();
    expect(check).toBeDisabled();
    expect(within(group).queryByText(/up to date/i)).toBeNull();
    expect(within(group).queryByText(/Couldn.t check for updates/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(within(group).queryByRole("button", { name: /Download update|Restart to update/ })).toBeNull();

    const tracks = within(group).getByRole("radiogroup", { name: "Update track" });
    expect(tracks).toHaveAttribute("data-update-track", "unavailable");
    const stable = within(tracks).getByRole("radio", { name: /^Stable/ });
    const nightly = within(tracks).getByRole("radio", { name: /Nightly/ });
    expect(stable).toHaveAttribute("data-track", "stable");
    expect(stable).toBeChecked();
    expect(stable).toHaveTextContent("Current");
    expect(stable).toHaveAttribute("aria-disabled", "true");
    expect(stable).toHaveClass("off");
    expect(stable).toHaveAttribute("tabindex", "-1");
    expect(nightly).toHaveAttribute("data-track", "nightly");
    expect(nightly).not.toBeChecked();
    expect(nightly).toHaveAttribute("aria-disabled", "true");
    expect(nightly).toHaveClass("off");
    expect(nightly).toHaveAttribute("tabindex", "-1");
    expect(within(tracks).queryByRole("radio", { name: /Beta/ })).toBeNull();
    expect(within(tracks).queryByText(/Planned/)).toBeNull();
    expect(within(group).queryByRole("button", { name: "Back to Stable" })).toBeNull();
    expect(within(group).queryByText(/Stable will be installed/)).toBeNull();

    const background = screen.getByRole("switch", { name: "Background checks" });
    expect(background).toBeChecked();
    expect(background).toBeDisabled();
    expect(screen.getByText("On; with no update channel no check runs and no update is offered.")).toBeVisible();
    view.unmount();
  }
});

it("s-x-maint-updates-unavailable: stale release/phase/error fields never override the no-channel state", async () => {
  mock.patchUpdates({ error: "This build has no update channel." });
  await setApp({
    unconfigured: true, latest: "0.2.0", notes: "## Stale release notes", can_apply: true, phase: "available",
    release_id: "stale-release-1", blocked_reason: "This build has no update channel.",
    update_error: "network", failed_phase: "downloading", failed_version: "0.43.0",
  });
  render(<MaintenanceSection />);
  const group = (await screen.findByRole("heading", { name: "App updates" })).closest("section") as HTMLElement;
  expect(group).toHaveAttribute("data-update-state", "unavailable");
  expect(await within(group).findByText("Updates aren't set up for this build.")).toBeVisible();
  expect(within(group).getByText("This build has no update channel.")).toBeVisible();
  expect(within(group).getByText("0.42.1 · not checked yet")).toBeVisible();
  expect(within(group).getByRole("button", { name: "Check for updates" })).toBeDisabled();
  expect(within(group).queryByText(/up to date/i)).toBeNull();
  expect(within(group).queryByRole("button", { name: /Download update|Restart to update/ })).toBeNull();
  expect(within(group).queryByText(/Stale release notes|Couldn.t download|Couldn.t install/)).toBeNull();
  expect(screen.queryByText("network")).toBeNull();
  const tracks = within(group).getByRole("radiogroup", { name: "Update track" });
  expect(within(tracks).getByRole("radio", { name: /^Stable/ })).toHaveAttribute("aria-disabled", "true");
  expect(within(tracks).getByRole("radio", { name: /Nightly/ })).toHaveAttribute("aria-disabled", "true");
  expect(screen.getByRole("switch", { name: "Background checks" })).toBeDisabled();
});
});
