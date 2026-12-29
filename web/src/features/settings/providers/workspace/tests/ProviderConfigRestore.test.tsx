import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { wire, wireWrites } from "../../../../../wire.test-support";
import { ProvidersSection } from "../../Providers";
import { snapshotClock, writeSuccessText } from "../areas/providerConfigRestore";

/** W10 `953de2e61` + W9 round 13: Restore previous version in Config — metadata, confirmation, success, refusals. */
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  mock.reset("providers-config-previous");
  useConnection.setState({ offline: false });
  await useWorkspace.getState().refreshEngines();
});
afterEach(() => {
  useConnection.setState({ offline: false });
});

const SEED_TIME = snapshotClock("2026-12-16T11:31:00Z");
const SHORT = "7c1e…9a2d";
/** Writes only; preference queries and config previews are reads. */
const mutations = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query") && !call.path.endsWith("/config/preview"));
const restoreRequests = () => wireWrites().filter((call) => call.method === "POST" && call.path === "/api/engines/codex/config/restore");
const configReads = () => wire().filter((call) => call.method === "GET" && call.path === "/api/engines/codex/config").length;
const openProvider = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  const table = await screen.findByRole("table", { name: "Providers" });
  await user.click(within(table).getByRole("button", { name: `Open ${name}` }));
  return screen.findByRole("heading", { level: 2, name });
};
const openTab = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  await user.click(await screen.findByRole("tab", { name: name === "Config" ? "Advanced" : name }));
  return screen.findByRole("tabpanel");
};
const alertWith = async (text: RegExp) => {
  const title = await screen.findByText("Restore wasn’t applied");
  const callout = title.closest(".pw-callout") as HTMLElement;
  expect(callout).toHaveTextContent(text);
  return callout;
};

describe("Restore previous version", () => {
  it("shows snapshot metadata, names the snapshot time in the confirmation, cancels without a request, and restores with readback and notice", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    // Orbyn-only defaults leaves provider files untouched: snapshot metadata is read-only and Restore waits for Edit supported profile.
    expect(await screen.findByText(`Snapshot written ${SEED_TIME} · sha256:${SHORT} · restores over generation sha256:codex-7f3a`)).toBeVisible();
    expect(screen.getByText("Available on this device · choose Edit supported profile")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Restore previous version" })).toBeNull();
    expect(screen.queryByText("Previous version · snapshot available")).toBeNull();
    // Nothing happens by itself: no restore and no write on load.
    expect(restoreRequests()).toEqual([]);
    expect(mutations()).toEqual([]);

    // Choosing Edit supported profile offers the snapshot and its Restore action; Cancel keeps the unsent edit and sends no request.
    await user.click(screen.getByRole("radio", { name: /Edit supported profile/ }));
    expect(await screen.findByText("Previous version · snapshot available")).toBeVisible();
    expect(screen.getByText(`Requires confirmation on this device · snapshot from ${SEED_TIME}`)).toBeVisible();
    expect(screen.getByRole("button", { name: "Restore previous version" })).toBeEnabled();
    const model = await screen.findByRole("textbox", { name: "Model value" });
    await user.clear(model);
    await user.type(model, "gpt-6-max");
    await user.click(screen.getByRole("button", { name: "Restore previous version" }));
    const dialog = await screen.findByRole("dialog", { name: `Restore the version from ${SEED_TIME}?` });
    expect(dialog).toHaveTextContent(`The current profile (~/.codex/config.toml) will be replaced by the snapshot taken at ${SEED_TIME}`);
    expect(dialog).toHaveTextContent(`sha256 ${SHORT}`);
    expect(dialog).toHaveTextContent("matches version sha256:codex-7f3a before writing");
    expect(dialog).toHaveTextContent("Nothing runs automatically");
    expect(restoreRequests()).toEqual([]);
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(restoreRequests()).toEqual([]);
    expect(screen.getByRole("textbox", { name: "Model value" })).toHaveValue("gpt-6-max");

    // Confirm: one request with the loaded view's generation, then readback, notice and consumed snapshot.
    const readsBefore = configReads();
    await user.click(screen.getByRole("button", { name: "Restore previous version" }));
    const confirm = await screen.findByRole("dialog", { name: `Restore the version from ${SEED_TIME}?` });
    await user.click(within(confirm).getByRole("button", { name: "Restore version" }));
    await waitFor(() => expect(restoreRequests()).toHaveLength(1));
    expect(restoreRequests()[0]?.body).toEqual({ expected_generation: "sha256:codex-7f3a" });
    expect(await screen.findByText(`Restored the version from ${SEED_TIME}`)).toBeVisible();
    expect(screen.getByText(/Prior generation: sha256:codex-7f3a\. Restored generation: sha256:codex-9e4b\./)).toBeVisible();
    expect(screen.getByText(/4 managed keys changed back to the snapshot\./)).toBeVisible();
    expect(screen.getByText(/snapshot was removed after the restore; comments and unknown fields were restored exactly/)).toBeVisible();
    await waitFor(() => expect(configReads()).toBeGreaterThan(readsBefore));
    const effective = await screen.findByRole("table", { name: "Effective configuration" });
    await waitFor(() => expect(within(effective).getAllByText("gpt-6-astra").length).toBeGreaterThan(0));
    expect(within(effective).getAllByText("high").length).toBeGreaterThan(0);
    // The restored profile replaces the unsent draft and the snapshot is consumed: Restore is gone.
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Model value" })).toHaveValue("gpt-6-astra"));
    expect(screen.queryByRole("button", { name: "Restore previous version" })).toBeNull();
    expect(screen.queryByText("Previous version · snapshot available")).toBeNull();
    expect(screen.getByText("No snapshot · nothing to restore")).toBeVisible();
    expect(screen.getByText("Not available · no snapshot")).toBeVisible();
    expect(mutations().filter((call) => call.path !== "/api/engines/codex/config/restore")).toEqual([]);
    expect(restoreRequests()).toHaveLength(1);
  });

  it("a stale generation 409 keeps the unsent draft and preview, re-reads, hides the pruned snapshot and never retries", async () => {
    mock.reset("providers-config-restore-conflict");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    await user.click(await screen.findByRole("radio", { name: /Edit supported profile/ }));
    const model = await screen.findByRole("textbox", { name: "Model value" });
    await user.clear(model);
    await user.type(model, "gpt-6-max");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "Preview changes" });
    await user.click(await screen.findByRole("button", { name: "Restore previous version" }));
    const dialog = await screen.findByRole("dialog", { name: `Restore the version from ${SEED_TIME}?` });
    const readsBefore = configReads();
    await user.click(within(dialog).getByRole("button", { name: "Restore version" }));
    const alert = await alertWith(/The profile file changed since it was read/);
    expect(alert).toHaveTextContent(/Nothing was written; your unsent draft and preview are kept/);
    await waitFor(() => expect(configReads()).toBeGreaterThan(readsBefore));
    // Draft and preview survive; the preview now names the older generation it was prepared against.
    expect(screen.getByRole("textbox", { name: "Model value" })).toHaveValue("gpt-6-max");
    expect(await screen.findByRole("table", { name: "Preview changes" })).toBeVisible();
    expect(screen.getByText(/prepared against an older generation/)).toBeVisible();
    // The external change pruned the snapshot: the action disappears and the fact says there is nothing to restore.
    expect(screen.queryByRole("button", { name: "Restore previous version" })).toBeNull();
    expect(screen.getByText("No snapshot · nothing to restore")).toBeVisible();
    expect(restoreRequests()).toHaveLength(1);
    expect(mutations().filter((call) => call.path !== "/api/engines/codex/config/restore")).toEqual([]);
    await act(async () => { await new Promise((resolve) => queueMicrotask(() => resolve(undefined))); });
    expect(restoreRequests()).toHaveLength(1);
  });

  it("404 no_previous_version names the refused restore, re-reads and hides the snapshot", async () => {
    mock.reset("providers-config-restore-missing");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    await user.click(await screen.findByRole("radio", { name: /Edit supported profile/ }));
    await user.click(await screen.findByRole("button", { name: "Restore previous version" }));
    const dialog = await screen.findByRole("dialog", { name: `Restore the version from ${SEED_TIME}?` });
    const readsBefore = configReads();
    await user.click(within(dialog).getByRole("button", { name: "Restore version" }));
    const alert = await alertWith(/No previous version is kept for this profile/);
    expect(alert).toHaveTextContent(/snapshot is no longer offered/);
    await waitFor(() => expect(configReads()).toBeGreaterThan(readsBefore));
    expect(screen.queryByRole("button", { name: "Restore previous version" })).toBeNull();
    expect(screen.getByText("No snapshot · nothing to restore")).toBeVisible();
    expect(restoreRequests()).toHaveLength(1);
    expect(mutations().filter((call) => call.path !== "/api/engines/codex/config/restore")).toEqual([]);
  });

  it("422 previous_unreadable names the unreadable snapshot and removes the action after re-reading", async () => {
    mock.reset("providers-config-restore-unreadable");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    await user.click(await screen.findByRole("radio", { name: /Edit supported profile/ }));
    await user.click(await screen.findByRole("button", { name: "Restore previous version" }));
    const dialog = await screen.findByRole("dialog", { name: `Restore the version from ${SEED_TIME}?` });
    const readsBefore = configReads();
    await user.click(within(dialog).getByRole("button", { name: "Restore version" }));
    const alert = await alertWith(/snapshot could not be read, so nothing was restored/);
    expect(alert).toHaveTextContent(/snapshot was removed/);
    await waitFor(() => expect(configReads()).toBeGreaterThan(readsBefore));
    expect(screen.queryByRole("button", { name: "Restore previous version" })).toBeNull();
    expect(screen.getByText("No snapshot · nothing to restore")).toBeVisible();
    expect(restoreRequests()).toHaveLength(1);
    expect(mutations().filter((call) => call.path !== "/api/engines/codex/config/restore")).toEqual([]);
  });

  it.each([
    ["providers-config-restore-locked", /Claude managed policy settings lock model/],
    ["providers-config-restore-locks-unknown", /could not be read, so Orbyn cannot tell whether they lock these values/],
  ] as const)("a managed-policy refusal (%s) keeps the snapshot and names the refusal without retrying", async (scenario, message) => {
    mock.reset(scenario);
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    await user.click(await screen.findByRole("radio", { name: /Edit supported profile/ }));
    await user.click(await screen.findByRole("button", { name: "Restore previous version" }));
    const dialog = await screen.findByRole("dialog", { name: `Restore the version from ${SEED_TIME}?` });
    const readsBefore = configReads();
    await user.click(within(dialog).getByRole("button", { name: "Restore version" }));
    const alert = await alertWith(message);
    expect(alert).toHaveTextContent(/Nothing was written; the snapshot is kept\. The profile was re-read\./);
    await waitFor(() => expect(configReads()).toBeGreaterThan(readsBefore));
    // The snapshot is still offered and nothing was written; no automatic retry.
    expect(await screen.findByRole("button", { name: "Restore previous version" })).toBeEnabled();
    expect(screen.getByText("Previous version · snapshot available")).toBeVisible();
    expect(restoreRequests()).toHaveLength(1);
    expect(mutations().filter((call) => call.path !== "/api/engines/codex/config/restore")).toEqual([]);
    await act(async () => { await new Promise((resolve) => queueMicrotask(() => resolve(undefined))); });
    expect(restoreRequests()).toHaveLength(1);
  });

  it("restores from the conflict state over the disk generation and clears the conflict", async () => {
    mock.reset("providers-config-conflict");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    await user.click(await screen.findByRole("radio", { name: /Edit supported profile/ }));
    const model = await screen.findByRole("textbox", { name: "Model value" });
    await user.clear(model);
    await user.type(model, "gpt-6-max");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "Preview changes" });
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    await screen.findByText("Conflict: model differs");
    expect(screen.getByText("Previous version · restore available after Re-read")).toBeVisible();
    // The conflict row carries the single Restore action over the disk generation.
    const restore = screen.getByRole("button", { name: "Restore previous version" });
    expect(restore).toBeEnabled();
    await user.click(restore);
    const dialog = await screen.findByRole("dialog", { name: /^Restore the version from \d{2}:\d{2}\?$/ });
    await user.click(within(dialog).getByRole("button", { name: "Restore version" }));
    await waitFor(() => expect(restoreRequests()).toHaveLength(1));
    expect(restoreRequests()[0]?.body).toEqual({ expected_generation: "sha256:codex-disk" });
    expect(await screen.findByText(/Restored the version from \d{2}:\d{2}/)).toBeVisible();
    expect(screen.getByText(/Prior generation: sha256:codex-disk\. Restored generation: sha256:codex-7f3a\./)).toBeVisible();
    expect(screen.getByText(/1 managed key changed back to the snapshot\./)).toBeVisible();
    // The conflict is cleared, the preview is gone and the consumed snapshot empties the Previous version box.
    expect(screen.queryByText("Conflict: model differs")).toBeNull();
    expect(screen.queryByRole("table", { name: "Preview changes" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Restore previous version" })).toBeNull();
    expect(screen.getByText("No snapshot · nothing to restore")).toBeVisible();
    const effective = await screen.findByRole("table", { name: "Effective configuration" });
    await waitFor(() => expect(within(effective).getAllByText("gpt-6-mini").length).toBeGreaterThan(0));
    expect(within(effective).getAllByText("medium").length).toBeGreaterThan(0);
    // Only the refused apply PUT (from reaching the conflict) and the restore POST were sent; no other write.
    const writeCalls = mutations().filter((call) => call.path !== "/api/engines/codex/config/restore");
    expect(writeCalls.filter((call) => !(call.method === "PUT" && call.path === "/api/engines/codex/config"))).toEqual([]);
    expect(writeCalls).toHaveLength(1);
  });

  it("hides Restore for an expired snapshot and an unsupported profile and sends no request", async () => {
    mock.reset("providers-config-restore-expired");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    await user.click(await screen.findByRole("radio", { name: /Edit supported profile/ }));
    expect(screen.queryByRole("button", { name: "Restore previous version" })).toBeNull();
    expect(screen.queryByText(/Previous version · snapshot available/)).toBeNull();
    expect(screen.getByText("No snapshot · nothing to restore")).toBeVisible();
    expect(screen.getByText("Not available · no snapshot")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "All providers" }));
    await openProvider(user, "OpenCode");
    await openTab(user, "Config");
    expect(await screen.findByText(/OpenCode keeps its configuration in its own JSON profile/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Restore previous version" })).toBeNull();
    expect(screen.getByText("No snapshot · Orbyn never edits an unsupported profile")).toBeVisible();
    expect(screen.getByText("Not offered · provider profile is not edited")).toBeVisible();
    expect(restoreRequests()).toEqual([]);
    expect(mutations()).toEqual([]);
  });

  it("UX-168: post-write confirmation reflects the updated snapshot state instead of denying restore", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    await user.click(await screen.findByRole("radio", { name: /Edit supported profile/ }));
    const model = await screen.findByRole("textbox", { name: "Model value" });
    await user.clear(model);
    await user.type(model, "gpt-6-max");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "Preview changes" });
    await user.click(screen.getByRole("button", { name: "Apply changes" }));

    expect(await screen.findByText(/Written · 1 change/)).toBeVisible();
    expect(screen.queryByText(/isn't available from this service yet/i)).toBeNull();
    expect(screen.getByText(/A previous-version snapshot was saved; use Restore previous version below/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Restore previous version" })).toBeEnabled();

    // Helper covers all three snapshot/prior_generation states accurately.
    expect(writeSuccessText({
      config: { previous: { generation: "g1", written_at: "2026-12-16T11:31:00Z", sha256: "abc" } },
      prior_generation: "g0",
    } as never)).toMatch(/Prior generation: g0\. A previous-version snapshot was saved/);
    expect(writeSuccessText({
      config: {},
      prior_generation: "g0",
    } as never)).toBe("The profile was updated atomically. Prior generation: g0. No previous-version snapshot is available to restore.");
    expect(writeSuccessText({
      config: {},
    } as never)).toBe("The profile was updated atomically. Comments and unknown fields were preserved.");
    expect(writeSuccessText({
      unchanged: true,
      config: { previous: { generation: "g1", written_at: "2026-12-16T11:31:00Z", sha256: "abc" } },
      prior_generation: "g0",
    } as never)).toBe("The profile already had these values; nothing was written.");
  });
});