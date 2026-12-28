import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { EngineStatus } from "../../../../../api/types";
import type { MockApi } from "../../../../../../mock/api";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { holdFetch, wire, wireWrites } from "../../../../../wire.test-support";
import { ProvidersSection } from "../../Providers";

/** Inline quick-fix actions on provider rows (Sign in / Add key / Locate) replace redundant amber SetupWatcher banners. */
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

/** Writes only: preference queries and engine refresh are reads. */
const writes = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query") && call.path !== "/api/engines/refresh");
const row = (name: string) => {
  const table = screen.getByRole("table", { name: "Providers" });
  return within(table).getByRole("button", { name: `Open ${name}` }).closest("tr") as HTMLElement;
};

describe("inline provider quick-fix actions", () => {
  it("replaces amber setup banners with inline Locate action and recovers via top Recheck without reload or write", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    expect(document.querySelector(".pw-setup-card")).toBeNull();

    const agyRow = row("Antigravity");
    expect(await within(agyRow).findByRole("button", { name: "Locate Antigravity" })).toBeVisible();
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Antigravity" })).toBeDisabled());
    expect(within(agyRow).getByRole("button", { name: "Open Antigravity" })).toBeEnabled();
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Codex" })).toBeEnabled());
    expect(writes()).toEqual([]);

    const beforeRefresh = wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).length;
    const actions = document.querySelector("[data-pw-index-actions]") as HTMLElement;
    await user.click(within(actions).getByRole("button", { name: "Recheck" }));
    await waitFor(() => expect(wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).length).toBeGreaterThan(beforeRefresh));
    await waitFor(() => expect(within(row("Antigravity")).getByText("Ready")).toBeVisible());
    await waitFor(() => expect(within(row("Antigravity")).queryByRole("button", { name: "Locate Antigravity" })).toBeNull());
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Antigravity" })).toBeEnabled());
    expect(writes()).toEqual([]);
  });

  it("offers inline Sign in on signed-out rows and opens Account & Connection", async () => {
    const user = userEvent.setup();
    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    expect(document.querySelector(".pw-setup-card")).toBeNull();

    const agyRow = row("Antigravity");
    expect(await within(agyRow).findByRole("button", { name: "Sign in to Antigravity" })).toBeVisible();
    expect(within(agyRow).queryByRole("button", { name: "Locate Antigravity" })).toBeNull();
    expect(screen.getByRole("switch", { name: "Use Antigravity" })).toBeDisabled();

    await user.click(within(agyRow).getByRole("button", { name: "Sign in to Antigravity" }));
    const heading = await screen.findByRole("heading", { level: 2, name: "Antigravity" });
    expect(heading).toBeVisible();
    expect(screen.getByRole("tab", { name: "Account & Connection", selected: true })).toBeVisible();
    const signInSection = document.getElementById("pw-sign-in") as HTMLElement;
    await waitFor(() => expect(signInSection.contains(document.activeElement)).toBe(true));
    expect(heading).not.toHaveFocus();

    await user.click(screen.getByRole("button", { name: "All providers" }));
    expect(await within(row("Antigravity")).findByRole("button", { name: "Sign in to Antigravity" })).toBeVisible();
  });

  it("offers inline Add key for DeepSeek when an API key is missing and opens Account & Connection", async () => {
    const user = userEvent.setup();
    mock.reset("providers");
    const engines = mock.handle("GET", "/api/engines").body as EngineStatus[];
    const deepseek = engines.find((engine) => engine.id === "deepseek")!;
    deepseek.auth = "logged_out";
    deepseek.sign_in_command = "dsh login";
    await useWorkspace.getState().refreshEngines();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });

    const dshRow = row("DeepSeek Harness");
    expect(await within(dshRow).findByRole("button", { name: "Add key for DeepSeek Harness" })).toBeVisible();
    expect(dshRow).not.toHaveTextContent("Sign in required");
    await user.click(within(dshRow).getByRole("button", { name: "Add key for DeepSeek Harness" }));
    expect(await screen.findByRole("heading", { level: 2, name: "DeepSeek Harness" })).toBeVisible();
    expect(await screen.findByText("API key required", { selector: ".pw-callout-title" })).toBeVisible();
    expect(screen.queryByRole("heading", { name: "API key settings" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Copy sign-in command" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Sign in" })).toBeNull();
    await user.click(screen.getByRole("tab", { name: "Advanced" }));
    expect(screen.getByText("Failed · Check your API key in Account & Connection.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Copy sign-in command" })).toBeNull();
    expect(writes()).toEqual([]);
  });

  it("offers inline Locate on a missing external DeepSeek CLI and opens the Locate executable dialog", async () => {
    const user = userEvent.setup();
    mock.reset("providers-deepseek-missing");
    await useWorkspace.getState().refreshEngines();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });

    const dshRow = row("DeepSeek Harness");
    await user.click(await within(dshRow).findByRole("button", { name: "Locate DeepSeek Harness" }));
    await waitFor(() => expect(screen.getByRole("dialog", { name: "Locate executable" })).toBeVisible());
    expect(screen.getByRole("heading", { name: /DeepSeek Harness/ })).toBeVisible();
  });

  it("opens Locate executable dialog directly from an inline Locate button", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    await user.click(await within(row("Antigravity")).findByRole("button", { name: "Locate Antigravity" }));
    expect(await screen.findByRole("dialog", { name: "Locate executable" })).toBeVisible();
    expect(screen.getByRole("heading", { name: /Antigravity/ })).toBeVisible();
  });

  it("UX-494: dismissing Locate returns focus to a visible provider-page control instead of document.body", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    const locate = await within(row("Antigravity")).findByRole("button", { name: "Locate Antigravity" });
    locate.focus();
    await user.keyboard("{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "Locate executable" });
    expect(within(dialog).getByRole("button", { name: "Close" })).toHaveFocus();
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Locate executable" })).toBeNull());
    await waitFor(() => {
      expect(document.activeElement).not.toBe(document.body);
      expect(document.querySelector(".pw-provider")?.contains(document.activeElement)).toBe(true);
      expect(document.activeElement?.tagName).toBe("BUTTON");
    });
    const headerLocate = screen.getAllByRole("button", { name: "Locate executable" })[0]!;
    await user.click(headerLocate);
    const reopened = await screen.findByRole("dialog", { name: "Locate executable" });
    await user.click(within(reopened).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(headerLocate).toHaveFocus());
  });

  it("UX-495: top Recheck restores focus after recovery, respects deliberate moves, and ignores programmatic refreshes", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    await within(row("Antigravity")).findByRole("button", { name: "Locate Antigravity" });
    const actions = document.querySelector("[data-pw-index-actions]") as HTMLElement;
    const recheck = within(actions).getByRole("button", { name: "Recheck" });
    const held = holdFetch("POST", "/api/engines/refresh", { times: 1 });
    recheck.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(recheck).toBeDisabled());
    const tmp = document.createElement("button");
    document.body.append(tmp); tmp.focus(); tmp.remove();
    expect(document.activeElement).toBe(document.body);
    held.release();
    await waitFor(() => expect(within(row("Antigravity")).getByText("Ready")).toBeVisible());
    await waitFor(() => expect(recheck).toHaveFocus());

    const heldAgain = holdFetch("POST", "/api/engines/refresh", { times: 1 });
    const addBtn = within(actions).getByRole("button", { name: "Add provider" });
    await user.keyboard("{Enter}");
    await waitFor(() => expect(recheck).toBeDisabled());
    addBtn.focus();
    heldAgain.release();
    await waitFor(() => expect(recheck).toBeEnabled());
    expect(addBtn).toHaveFocus();

    // Programmatic onRecheck from ConnectionsArea (e.g. sign-out/polling) must not steal focus to header Recheck.
    await user.click(within(row("Antigravity")).getByRole("button", { name: "Open Antigravity" }));
    await screen.findByRole("heading", { level: 2, name: "Antigravity" });
    const runtimeBtn = await screen.findByRole("button", { name: "Install managed Antigravity runtime" });
    const heldReadiness = holdFetch("GET", "/api/engines/antigravity/readiness", { times: 1 });
    const backBtn = screen.getByRole("button", { name: "All providers" });
    await user.click(runtimeBtn);
    backBtn.focus();
    heldReadiness.release();
    await waitFor(() => expect(screen.getByRole("button", { name: "Recheck" })).toBeEnabled());
    expect(backBtn).toHaveFocus();
  });
});
