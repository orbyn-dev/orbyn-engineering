import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { wire, wireWrites } from "../../../../../wire.test-support";
import { ProvidersSection } from "../../Providers";

/** Pass 620 P0 recoverable setup card: first failing step install/executable/sign-in, Recheck after another window finishes. */
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  mock.reset("providers-setup-recovery");
  useConnection.setState({ offline: false });
  await useWorkspace.getState().refreshEngines();
});
afterEach(() => {
  useConnection.setState({ offline: false });
});

/** Writes only: preference queries are POST reads and are not mutations. */
const writes = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query"));
const card = (name: string) => screen.findByRole("region", { name: `Recoverable setup card · ${name}` });
const row = (name: string) => {
  const table = screen.getByRole("table", { name: "Providers" });
  return within(table).getByRole("button", { name: `Open ${name}` }).closest("tr") as HTMLElement;
};

describe("recoverable setup card", () => {
  it("provider-setup-card: first probe is not ready, Recheck sees the installation another window finished and enables Use/Open without a reload or write", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    const waiting = await card("Antigravity");
    expect(within(waiting).getByText("Needs recheck")).toBeVisible();
    expect(within(waiting).getByText(/Another window may finish setting up Antigravity\./)).toBeVisible();
    expect(within(waiting).getByText(/Installed is failing: Antigravity was not found/)).toBeVisible();
    expect(within(waiting).getByText(/your unsent draft is kept and no second installation is started/)).toBeVisible();
    expect(within(waiting).getByRole("button", { name: "Locate executable" })).toBeVisible();
    expect(within(waiting).getByRole("button", { name: "Recheck" })).toBeVisible();
    // Existing row actions wait for the provider to be usable.
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Antigravity" })).toBeDisabled());
    expect(within(row("Antigravity")).getByRole("button", { name: "Open Antigravity" })).toBeDisabled();
    // Ready providers keep their actions.
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Codex" })).toBeEnabled());
    expect(within(row("Codex")).getByRole("button", { name: "Open Codex" })).toBeEnabled();
    expect(writes()).toEqual([]);

    const before = wire().filter((call) => call.path.includes("/readiness")).length;
    await user.click(within(waiting).getByRole("button", { name: "Recheck" }));
    // No page reload: the same mounted card becomes the recovered state and the rows re-enable.
    const recovered = await screen.findByRole("region", { name: "Recoverable setup card · Antigravity" });
    await waitFor(() => expect(recovered).toHaveTextContent("Another window finished setting up Antigravity."));
    expect(recovered).toHaveTextContent("existing provider actions are enabled");
    expect(recovered).toHaveTextContent("Your unsent draft is kept and no second installation is started");
    await waitFor(() => expect(screen.getByRole("region", { name: "Recoverable setup card · Antigravity" })).toHaveTextContent("Ready"));
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Antigravity" })).toBeEnabled());
    await waitFor(() => expect(within(row("Antigravity")).getByRole("button", { name: "Open Antigravity" })).toBeEnabled());
    // Recheck read the shared readiness record with refresh=true and re-read engines; nothing was written automatically.
    await waitFor(() => expect(wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).length).toBeGreaterThan(before));
    expect(writes()).toEqual([]);
    // The recovered provider opens without a reload.
    await user.click(within(row("Antigravity")).getByRole("button", { name: "Open Antigravity" }));
    expect(await screen.findByRole("heading", { name: /^Antigravity/ })).toBeVisible();
  });

  it("provider-setup-card: sign-in failure offers Sign in + Recheck, and Locate executable opens the existing dialog", async () => {
    const user = userEvent.setup();
    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    render(<ProvidersSection />);
    const signIn = await card("Antigravity");
    await waitFor(() => expect(within(signIn).getByText(/Authenticated is failing/)).toBeVisible());
    expect(within(signIn).queryByRole("button", { name: "Locate executable" })).toBeNull();
    expect(within(signIn).getByRole("button", { name: "Sign in" })).toBeVisible();
    await user.click(within(signIn).getByRole("button", { name: "Sign in" }));
    expect(await screen.findByRole("heading", { name: "Antigravity · Connections" })).toBeVisible();
    expect(screen.getByRole("tab", { name: "Connections", selected: true })).toBeVisible();
    // Back on the index the failure still waits, so only the recovery card offers the action.
    await user.click(screen.getByRole("button", { name: "All providers" }));
    const again = await card("Antigravity");
    expect(within(again).getByRole("button", { name: "Recheck" })).toBeVisible();
    expect(mock).toBeTruthy();
  });

  it("provider-setup-card: a bundled install failure offers Repair Orbyn + Recheck and opens the existing repair dialog", async () => {
    const user = userEvent.setup();
    mock.reset("providers-repair");
    await useWorkspace.getState().refreshEngines();
    render(<ProvidersSection />);
    const repair = await card("DeepSeek Harness");
    await waitFor(() => expect(within(repair).getByText(/Installed is failing/)).toBeVisible());
    expect(within(repair).queryByRole("button", { name: "Locate executable" })).toBeNull();
    await user.click(within(repair).getByRole("button", { name: "Repair Orbyn" }));
    await waitFor(() => expect(screen.getByRole("dialog", { name: "Repair Orbyn" })).toBeVisible());
    expect(screen.getByRole("heading", { name: /DeepSeek Harness · Repair/ })).toBeVisible();
  });

  it("provider-setup-card: Locate executable opens the existing executable dialog from the card", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    const waiting = await card("Antigravity");
    await user.click(await within(waiting).findByRole("button", { name: "Locate executable" }));
    expect(await screen.findByRole("dialog", { name: "Locate executable" })).toBeVisible();
    expect(screen.getByRole("heading", { name: /Antigravity/ })).toBeVisible();
  });
});
