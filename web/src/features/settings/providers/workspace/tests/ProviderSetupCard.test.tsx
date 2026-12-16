import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import { refreshEngineReadiness } from "../../../../../product/engines/readiness";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { holdFetch, wire, wireWrites } from "../../../../../wire.test-support";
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

    const beforeRefresh = wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).length;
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
    await waitFor(() => expect(wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).length).toBeGreaterThan(beforeRefresh));
    // Scoped to the clicked provider: no other provider gets a refresh probe from this Recheck.
    const probes = wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).slice(beforeRefresh);
    expect(probes.length).toBeGreaterThan(0);
    expect(probes.every((call) => call.path === "/api/engines/antigravity/readiness?refresh=true")).toBe(true);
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
    // The installed-not-usable callout must not keep an enabled Open while the same failure holds the row actions.
    const callout = screen.getByText("Installed is not usable").closest(".pw-callout") as HTMLElement;
    await waitFor(() => expect(within(callout).getByRole("button", { name: "Open Antigravity" })).toBeDisabled());
    expect(within(row("Antigravity")).getByRole("button", { name: "Open Antigravity" })).toBeDisabled();
    expect(screen.getByRole("switch", { name: "Use Antigravity" })).toBeDisabled();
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

  it("provider-setup-card: a failed Recheck surfaces the error on the card, keeps the last record and recovers on retry", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    const waiting = await card("Antigravity");
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Antigravity" })).toBeDisabled());
    const realHandle = mock.handle.bind(mock);
    let fail = true;
    vi.spyOn(mock, "handle").mockImplementation((method, url, body, confirm) => {
      if (fail && method === "GET" && url === "/api/engines/antigravity/readiness?refresh=true") {
        return { status: 503, body: { code: "engine_unreachable", message: "The engine did not answer." } };
      }
      return realHandle(method, url, body, confirm);
    });

    await user.click(within(waiting).getByRole("button", { name: "Recheck" }));
    const alert = await within(waiting).findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t recheck Antigravity");
    expect(alert).toHaveTextContent(/Showing the last known record/);
    // No silent 'Needs recheck': the old record stays and the failure is named.
    expect(within(waiting).getByText("Needs recheck")).toBeVisible();
    expect(waiting).toHaveTextContent("Installed is failing: Antigravity was not found");
    expect(screen.getByRole("switch", { name: "Use Antigravity" })).toBeDisabled();
    expect(writes()).toEqual([]);

    // Retry once the service answers: the shared error clears and the same card becomes recovered.
    fail = false;
    await user.click(within(waiting).getByRole("button", { name: "Recheck" }));
    await waitFor(() => expect(screen.getByRole("region", { name: "Recoverable setup card · Antigravity" })).toHaveTextContent("Another window finished setting up Antigravity."));
    expect(screen.queryByText(/Couldn’t recheck Antigravity/)).toBeNull();
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Antigravity" })).toBeEnabled());
    expect(writes()).toEqual([]);
  });

  it("provider-setup-card: Recheck issues a fresh probe instead of joining an older in-flight probe and drops its late failure", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    const waiting = await card("Antigravity");
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Antigravity" })).toBeDisabled());
    // The last record of the first probe: an older probe that started before another window finished would answer this.
    const staleRecord = mock.handle("GET", "/api/engines/antigravity/readiness").body;
    const realHandle = mock.handle.bind(mock);
    let staleServed = false;
    vi.spyOn(mock, "handle").mockImplementation((method, url, body, confirm) => {
      if (!staleServed && method === "GET" && url === "/api/engines/antigravity/readiness?refresh=true") {
        staleServed = true;
        return { status: 200, body: staleRecord };
      }
      return realHandle(method, url, body, confirm);
    });
    const held = holdFetch("GET", /\/api\/engines\/antigravity\/readiness\?refresh=true/, { times: 1 });
    let older!: ReturnType<typeof refreshEngineReadiness>;
    await act(async () => { older = refreshEngineReadiness("antigravity"); });
    // The older probe is held in flight before the card's Recheck is clicked.
    expect(wire().some((call) => call.path === "/api/engines/antigravity/readiness?refresh=true")).toBe(true);

    // Clicking Recheck while the older probe is in flight must start a fresh probe (which sees the finished installation).
    await user.click(within(waiting).getByRole("button", { name: "Recheck" }));
    const recovered = await screen.findByRole("region", { name: "Recoverable setup card · Antigravity" });
    await waitFor(() => expect(recovered).toHaveTextContent("Another window finished setting up Antigravity."));
    const probes = wire().filter((call) => call.path === "/api/engines/antigravity/readiness?refresh=true");
    expect(probes.length).toBeGreaterThanOrEqual(2);
    expect(wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true") && !call.path.includes("antigravity"))).toEqual([]);

    // The older probe answers late with the pre-completion failure: it is dropped and the card stays recovered.
    await act(async () => { held.release(); await older; });
    await waitFor(() => expect(screen.getByRole("region", { name: "Recoverable setup card · Antigravity" })).toHaveTextContent("Another window finished setting up Antigravity."));
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Antigravity" })).toBeEnabled());
    expect(screen.queryByText(/Couldn’t recheck Antigravity/)).toBeNull();
    expect(writes()).toEqual([]);
  });
});
