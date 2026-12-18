import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { wire, wireWrites } from "../../../../wire.test-support";
import { ProvidersSection } from "../Providers";

/** provider-behavior, provider-behavior-stale: live requested/sent/confirmed readback, account-default writes, role defaults. */
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  mock.reset("providers");
  useConnection.setState({ offline: false });
  useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "Orbyn App" }, { id: "p-two", name: "Second" }] as never, error: null, loading: false } });
  await useWorkspace.getState().refreshEngines();
});
afterEach(() => {
  useConnection.setState({ offline: false });
});

const openProvider = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  await screen.findByRole("table", { name: "Providers" });
  await user.click(await screen.findByRole("button", { name }));
  return screen.findByRole("heading", { name: new RegExp(`^${name}`) });
};
const openTab = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  await user.click(await screen.findByRole("tab", { name }));
  return screen.findByRole("tabpanel");
};
const writes = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query"));

describe("behavior readback and account defaults", () => {
  it("provider-behavior: requested comes from the saved account default, sent/confirmed from the last actual turn; save and clear write the service", async () => {
    mock.reset("providers-behavior");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "DeepSeek Harness");
    await openTab(user, "Behavior");
    await user.click(await screen.findByText("Resolution details", { selector: "summary" }));
    const table = await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    const row = (label: string) => within(table).getByText(label, { selector: "b" }).closest("tr") as HTMLElement;
    await waitFor(() => expect(within(row("Reasoning effort")).getAllByText("High").length).toBeGreaterThan(0));
    expect(within(row("Reasoning effort")).getByText("effort=high")).toBeVisible();
    expect(within(row("Model")).getAllByText("deepseek-chat").length).toBeGreaterThan(0);
    expect(within(row("Model")).getByText("model=deepseek-chat")).toBeVisible();
    // The account default layer is applied and the harness default is not.
    const layers = screen.getByRole("table", { name: "Selection layers" });
    const layerRow = (name: string) => within(layers).getByText(name, { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(layerRow("Account default")).getByText("Applied")).toBeVisible();
    expect(within(layerRow("Harness default")).getByText("Not applied")).toBeVisible();
    expect(screen.getByText(/Requested is the saved Orbyn-only account default/)).toBeVisible();

    // Change effort and save: PUT carries model, effort, options and the generation the view was read at.
    await user.selectOptions(screen.getByRole("combobox", { name: "Account default reasoning effort" }), "low");
    await user.click(screen.getByRole("button", { name: "Save account default" }));
    await waitFor(() => expect(screen.getByText("Account default updated")).toBeVisible());
    const saved = writes().find((call) => call.method === "PUT" && call.path === "/api/engines/deepseek/behavior");
    expect(saved?.body).toMatchObject({ model: "deepseek-chat", effort: "low", options: {} });
    expect((saved?.body as { expected_generation?: string }).expected_generation).toMatch(/^sha256:/);
    await waitFor(() => expect(within(row("Reasoning effort")).getByText("Low")).toBeVisible());

    // Clear returns the connection to the harness default.
    await user.click(screen.getByRole("button", { name: "Clear account default" }));
    await waitFor(() => expect(screen.getByText("Account default cleared; the harness default applies again.")).toBeVisible());
    expect(writes().some((call) => call.method === "DELETE" && call.path === "/api/engines/deepseek/behavior")).toBe(true);
    await waitFor(() => expect(within(layerRow("Harness default")).getByText("Applied")).toBeVisible());
    expect(within(layerRow("Account default")).getByText("Not applied")).toBeVisible();
    expect(screen.getByText("No Orbyn-only account default is saved; the harness default applies.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Clear account default" })).toBeDisabled();
  });

  it("provider-behavior-stale: a 409 model_generation_stale is shown and writes nothing; a second save after re-read succeeds", async () => {
    mock.reset("providers-behavior-stale");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "DeepSeek Harness");
    await openTab(user, "Behavior");
    await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    await user.selectOptions(await screen.findByRole("combobox", { name: "Account default reasoning effort" }), "low");
    await user.click(screen.getByRole("button", { name: "Save account default" }));
    expect(await screen.findByText(/The saved model choice changed since it was read/)).toBeVisible();
    expect(screen.getByText(/The new view is shown; review it and save again/)).toBeVisible();
    const first = writes().filter((call) => call.method === "PUT" && call.path === "/api/engines/deepseek/behavior");
    expect(first).toHaveLength(1);
    // The view is re-read; saving again sends the fresh generation and succeeds.
    await user.click(screen.getByRole("button", { name: "Save account default" }));
    await waitFor(() => expect(screen.getByText("Account default updated")).toBeVisible());
    expect(writes().filter((call) => call.method === "PUT" && call.path === "/api/engines/deepseek/behavior")).toHaveLength(2);
  });

  it("provider-behavior: a saved Max no longer offered is preserved, a replacement can be saved, and the warning clears", async () => {
    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Pi");
    await openTab(user, "Behavior");
    expect(await screen.findByText("Saved choice Max isn’t offered for example/atlas-coder-2")).toBeVisible();
    await user.click(screen.getByText("Resolution details", { selector: "summary" }));
    const table = await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    const effort = within(table).getByText("Thinking", { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(effort).getByText("Max (not offered)")).toBeVisible();
    expect(within(effort).getByText("Not sent — replacement requested")).toBeVisible();
    // The editor lists the current model's own offered thinking values, not the engine-wide matrix.
    const effortSelect = screen.getByRole("combobox", { name: "Account default thinking" });
    expect(within(effortSelect).getByRole("option", { name: "High" })).toBeInTheDocument();
    expect(within(effortSelect).queryByRole("option", { name: "Max" })).toBeNull();
    await user.selectOptions(effortSelect, "low");
    await user.click(screen.getByRole("button", { name: "Save account default" }));
    await waitFor(() => expect(screen.getByText("Account default updated")).toBeVisible());
    const put = writes().find((call) => call.method === "PUT" && call.path === "/api/engines/pi/behavior");
    expect(put?.body).toMatchObject({ model: "example/atlas-coder-2", effort: "low", options: {} });
    await waitFor(() => expect(screen.queryByText(/Saved choice Max isn’t offered/)).toBeNull());
    expect(within(table).getByText("Low")).toBeVisible();
  });

  it("provider-behavior: an unsupported option from the service is shown and nothing is claimed as saved", async () => {
    mock.reset("providers-behavior");
    await useWorkspace.getState().refreshEngines();
    mock.fail("/api/engines/deepseek/behavior", 1, 422, "unsupported_option", "deepseek-chat does not offer max for Reasoning effort. It offers: off, low, medium, high.", "PUT");
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "DeepSeek Harness");
    await openTab(user, "Behavior");
    await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    await user.click(screen.getByRole("button", { name: "Save account default" }));
    expect(await screen.findByText(/deepseek-chat does not offer max for Reasoning effort/)).toBeVisible();
    expect(screen.queryByText("Account default updated")).toBeNull();
  });

  it("provider-behavior: project role defaults are listed, saved with the provider selection record, previewed as a layer and removed", async () => {
    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Claude Code");
    await openTab(user, "Behavior");
    await user.click(await screen.findByText("Resolution details", { selector: "summary" }));
    await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    const roles = await screen.findByRole("table", { name: "Project role defaults" });
    expect(within(roles).getByText("reviewer", { selector: "b" })).toBeVisible();
    expect(within(roles).getByText(/opus-4\.6 · high/)).toBeVisible();

    // Preview the project-role layer for reviewer: it replaces the account default's effort and model.
    await user.selectOptions(screen.getByRole("combobox", { name: "Layer preview role" }), "reviewer");
    await waitFor(() => expect(wire().some((call) => call.path.includes("/behavior?") && call.path.includes("role=reviewer"))).toBe(true));
    const reviewerDetails = (await screen.findByText("Resolution details", { selector: "summary" })).closest("details")!;
    if (!reviewerDetails.open) await user.click(within(reviewerDetails).getByText("Resolution details", { selector: "summary" }));
    const layers = await screen.findByRole("table", { name: "Selection layers" });
    const layerRow = (name: string) => within(layers).getByText(name, { selector: "b" }).closest("tr") as HTMLElement;
    await waitFor(() => expect(within(layerRow("Project role")).getByText("Applied")).toBeVisible());
    expect(within(layerRow("Account default")).getByText("Not applied")).toBeVisible();
    expect(within(layerRow("Project role")).getByText(/opus-4\.6 · high/)).toBeVisible();

    // Save a role default: PUT with a version-2 selection record naming the provider.
    await user.type(screen.getByLabelText("Role slug"), "builder");
    await user.selectOptions(screen.getByRole("combobox", { name: "Role default model" }), "opus-4.6");
    await user.selectOptions(screen.getByRole("combobox", { name: "Role default effort" }), "high");
    await user.click(screen.getByRole("button", { name: "Save role default" }));
    await waitFor(() => expect(screen.getByText("Role default saved for builder.")).toBeVisible());
    const save = writes().find((call) => call.method === "PUT" && call.path === "/api/projects/p-app/behavior/role-defaults/builder");
    expect(save?.body).toEqual({ selection: { version: 2, provider: "claude", model: "opus-4.6", effort: { id: "high" }, options: {} } });
    const after = await screen.findByRole("table", { name: "Project role defaults" });
    expect(within(after).getByText("builder", { selector: "b" })).toBeVisible();

    // A bad role slug is refused before any request.
    await user.type(screen.getByLabelText("Role slug"), "Bad Role");
    await user.click(screen.getByRole("button", { name: "Save role default" }));
    expect(await screen.findByText("A role is lowercase letters, digits, - or _, at most 32 characters.")).toBeVisible();
    expect(writes().filter((call) => call.path.includes("/role-defaults/"))).toHaveLength(1);

    // Remove the seeded reviewer role.
    await user.click(screen.getByRole("button", { name: "Remove role default reviewer" }));
    await waitFor(() => expect(screen.getByText("Role default removed for reviewer.")).toBeVisible());
    expect(writes().some((call) => call.method === "DELETE" && call.path === "/api/projects/p-app/behavior/role-defaults/reviewer")).toBe(true);
  });

  it("provider-role-defaults: the applied role's row reads Replacement required only when the role layer is applied and its saved choice is unavailable", async () => {
    mock.reset("providers-role-defaults");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Pi");
    await openTab(user, "Behavior");
    await user.click(await screen.findByText("Resolution details", { selector: "summary" }));
    await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    await screen.findByRole("table", { name: "Project role defaults" });
    // Re-query after each layer change: the behavior read reloads and the section remounts.
    const table = () => screen.getByRole("table", { name: "Project role defaults" });
    const row = (name: string) => within(table()).getByText(name, { selector: "b" }).closest("tr") as HTMLElement;
    // The three Pi role defaults preserve their saved selections; nothing is applied until a layer preview role is chosen.
    expect(within(row("reviewer")).getByText("example/atlas-coder-2 · high")).toBeVisible();
    expect(within(row("builder")).getByText("example/atlas-coder-2 · max")).toBeVisible();
    expect(within(row("chief")).getByText("example/atlas-coder-2 · low")).toBeVisible();
    expect(within(row("builder")).queryByText("Replacement required")).toBeNull();
    expect(within(row("reviewer")).queryByText("Layer preview")).toBeNull();

    // Previewing builder applies the project-role layer; its saved Max is no longer offered, so the row reads Replacement required.
    const preview = screen.getByRole("combobox", { name: "Layer preview role" });
    await user.selectOptions(preview, "builder");
    expect(await within(row("builder")).findByText("Replacement required")).toBeVisible();
    expect(within(row("builder")).getByText("Layer preview")).toBeVisible();
    expect(within(row("reviewer")).queryByText("Replacement required")).toBeNull();
    expect(screen.getByText("Saved choice Max isn’t offered for example/atlas-coder-2")).toBeVisible();
    const openDetails = async () => {
      const details = (await screen.findByText("Resolution details", { selector: "summary" })).closest("details")!;
      if (!details.open) await user.click(within(details).getByText("Resolution details", { selector: "summary" }));
    };
    await openDetails();
    const layerRow = (name: string) => within(screen.getByRole("table", { name: "Selection layers" })).getByText(name, { selector: "b" }).closest("tr") as HTMLElement;
    await waitFor(() => expect(within(layerRow("Project role")).getByText("Applied")).toBeVisible());
    expect(within(layerRow("Account default")).getByText("Not applied")).toBeVisible();
    expect(wire().some((call) => call.path.includes("behavior?") && call.path.includes("role=builder"))).toBe(true);

    // Previewing reviewer applies a role whose High is offered: no Replacement required and no warning. The behavior read
    // remounts the section, so the preview select is queried fresh each time.
    await user.selectOptions(screen.getByRole("combobox", { name: "Layer preview role" }), "reviewer");
    await waitFor(() => expect(within(row("reviewer")).getByText("Layer preview")).toBeVisible());
    await waitFor(() => expect(screen.queryByText(/Saved choice Max isn’t offered/)).toBeNull());
    expect(within(row("reviewer")).queryByText("Replacement required")).toBeNull();
    expect(within(row("builder")).queryByText("Replacement required")).toBeNull();

    // With no preview role the layer is not applied: the account default's Max is still unavailable, but no role row is marked.
    await user.selectOptions(screen.getByRole("combobox", { name: "Layer preview role" }), "");
    await waitFor(() => expect(screen.getByText("Saved choice Max isn’t offered for example/atlas-coder-2")).toBeVisible());
    expect(within(row("builder")).queryByText("Replacement required")).toBeNull();
    expect(within(row("reviewer")).queryByText("Layer preview")).toBeNull();
    await openDetails();
    await waitFor(() => expect(within(layerRow("Project role")).getByText("Not applied")).toBeVisible());
  });
});
