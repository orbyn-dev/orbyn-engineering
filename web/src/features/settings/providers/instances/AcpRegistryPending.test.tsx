import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { AcpRegistryEntry } from "../../../../api/types";
import { forgetKept } from "../../../../lib/keptData";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { holdFetch, wireWrites } from "../../../../wire.test-support";
import { AcpRegistryView } from "../AcpRegistry";
import { useEngineUpdates } from "../engineUpdates";
import { makeEngine } from "../workspace/tests/test-support";

const INITIAL_WORKSPACE = useWorkspace.getState();

let mock: MockApi;

beforeEach(async () => {
  forgetKept();
  useConnection.setState({ offline: false, serviceDown: false, remote: false });
  useUi.setState({ toasts: [] });
  useEngineUpdates.setState({ running: {}, said: {}, logs: {}, ended: {} });
  mock = installMockFetch();
  await useWorkspace.getState().refreshEngines();
});

afterEach(() => {
  vi.restoreAllMocks();
  forgetKept();
  useConnection.setState({ offline: false, serviceDown: false, remote: false });
  useUi.setState({ toasts: [] });
  useEngineUpdates.setState({ running: {}, said: {}, logs: {}, ended: {} });
  useWorkspace.setState({
    engines: INITIAL_WORKSPACE.engines,
    refreshEngines: INITIAL_WORKSPACE.refreshEngines,
  });
});

const getButton = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });

function stubRegistryEntries(entries: AcpRegistryEntry[]) {
  const base = fetch;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if ((init?.method ?? "GET") === "GET" && url.startsWith("/api/acp/registry?")) {
        return new Response(JSON.stringify(entries), { status: 200 });
      }
      return base(input, init);
    }),
  );
}

async function setupTwoUpdatableEntries() {
  mock.setEngines([
    makeEngine({ id: "gemini", name: "Gemini CLI", tier: "acp", version: "0.9.2" }),
    makeEngine({ id: "acp-goose", name: "Goose", tier: "acp", version: "1.0.0" }),
  ]);
  await useWorkspace.getState().refreshEngines();
  stubRegistryEntries([
    { id: "gemini", name: "Gemini CLI", version: "0.31.0", description: "Google", installable: ["npx"], engine: "gemini" },
    { id: "goose", name: "Goose", version: "1.2.0", description: "Block", installable: ["binary"], engine: "acp-goose" },
  ]);
}

describe("UX-668: AcpRegistryView concurrent installs and updates", () => {
  it("tracks overlapping installs per row, guards same-tick repeat clicks, and settles first-then-second (failure then success)", async () => {
    const user = userEvent.setup();
    mock.fail("/api/acp/registry/kimi", 1, 422, "unsupported", "Archive digest mismatch.", "POST");
    const heldKimi = holdFetch("POST", "/api/acp/registry/kimi", { times: 1 });
    const heldGoose = holdFetch("POST", "/api/acp/registry/goose", { times: 1 });

    render(<AcpRegistryView onBack={() => undefined} />);
    const kimiBtn = await screen.findByRole<HTMLButtonElement>("button", { name: "Install Kimi Code" });
    const gooseBtn = getButton("Install Goose");

    // Two synchronous same-tick clicks before React commits must send only 1 request.
    fireEvent.click(kimiBtn);
    fireEvent.click(kimiBtn);
    await waitFor(() => expect(kimiBtn).toHaveAttribute("aria-busy", "true"));
    expect(kimiBtn).toBeDisabled();
    expect(gooseBtn).toBeEnabled();

    // Starting second install via keyboard Enter must keep first row locked.
    gooseBtn.focus();
    expect(gooseBtn).toHaveFocus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(gooseBtn).toHaveAttribute("aria-busy", "true"));

    expect(kimiBtn).toBeDisabled();
    expect(kimiBtn).toHaveAttribute("aria-busy", "true");
    expect(kimiBtn).toHaveTextContent("Installing…");
    expect(gooseBtn).toBeDisabled();
    expect(gooseBtn).toHaveTextContent("Installing…");

    await user.click(kimiBtn);
    fireEvent.click(gooseBtn);
    expect(wireWrites()).toEqual([
      { method: "POST", path: "/api/acp/registry/kimi", body: { distribution: "binary" } },
      { method: "POST", path: "/api/acp/registry/goose", body: { distribution: "binary" } },
    ]);

    // First fails: only Kimi unlocks with toast and focus eligibility; Goose stays locked.
    act(() => heldKimi.release());
    await waitFor(() => expect(getButton("Install Kimi Code")).toBeEnabled());
    expect(getButton("Install Kimi Code")).not.toHaveAttribute("aria-busy", "true");
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Couldn't install Kimi Code. Archive digest mismatch.");
    getButton("Install Kimi Code").focus();
    expect(getButton("Install Kimi Code")).toHaveFocus();

    expect(getButton("Install Goose")).toBeDisabled();
    expect(getButton("Install Goose")).toHaveAttribute("aria-busy", "true");

    // Second succeeds: Goose unlocks.
    act(() => heldGoose.release());
    await waitFor(() => expect(getButton("Install Goose")).toBeEnabled());
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Goose installed");
  });

  it("settles overlapping installs in second-then-first order and preserves offline gating while pending", async () => {
    const user = userEvent.setup();
    mock.fail("/api/acp/registry/goose", 1, 500, "install_failed", "Network reset.", "POST");
    const heldKimi = holdFetch("POST", "/api/acp/registry/kimi", { times: 1 });
    const heldGoose = holdFetch("POST", "/api/acp/registry/goose", { times: 1 });

    render(<AcpRegistryView onBack={() => undefined} />);
    await screen.findByRole("button", { name: "Install Kimi Code" });

    await user.click(getButton("Install Kimi Code"));
    await user.click(getButton("Install Goose"));
    await waitFor(() => expect(getButton("Install Goose")).toHaveAttribute("aria-busy", "true"));

    // Second settles first (failure): only Goose unlocks.
    act(() => heldGoose.release());
    await waitFor(() => expect(getButton("Install Goose")).toBeEnabled());
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Couldn't install Goose. Network reset.");
    expect(getButton("Install Kimi Code")).toBeDisabled();
    expect(getButton("Install Kimi Code")).toHaveAttribute("aria-busy", "true");

    // Disconnect while Kimi is still pending, then reconnect: idle Goose toggles, pending Kimi stays locked.
    act(() => useConnection.setState({ offline: true }));
    expect(screen.getByRole("status")).toHaveTextContent(/you're offline/i);
    expect(getButton("Install Goose")).toBeDisabled();
    fireEvent.click(getButton("Install Goose"));
    expect(wireWrites()).toHaveLength(2);

    act(() => useConnection.setState({ offline: false }));
    expect(getButton("Install Goose")).toBeEnabled();
    expect(getButton("Install Kimi Code")).toBeDisabled();

    act(() => heldKimi.release());
    await waitFor(() => expect(getButton("Install Kimi Code")).toBeEnabled());
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Kimi Code installed");
  });

  it("tracks overlapping updates per row, guards same-tick clicks, settles in both orders, and isolates useEngineUpdates", async () => {
    const user = userEvent.setup();
    await setupTwoUpdatableEntries();
    mock.fail("/api/acp/registry/gemini/update", 1, 502, "update_failed", "Archive download timed out.", "POST");
    const heldGemini = holdFetch("POST", "/api/acp/registry/gemini/update", { times: 1 });
    const heldGoose = holdFetch("POST", "/api/acp/registry/goose/update", { times: 1 });

    render(<AcpRegistryView onBack={() => undefined} />);
    const updateGemini = await screen.findByRole<HTMLButtonElement>("button", { name: "Update Gemini CLI" });
    const updateGoose = getButton("Update Goose");

    // Two synchronous same-tick clicks before commit must send only 1 request.
    fireEvent.click(updateGemini);
    fireEvent.click(updateGemini);
    await waitFor(() => expect(updateGemini).toHaveAttribute("aria-busy", "true"));

    updateGoose.focus();
    expect(updateGoose).toHaveFocus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(updateGoose).toHaveAttribute("aria-busy", "true"));

    expect(updateGemini).toBeDisabled();
    expect(updateGemini).toHaveTextContent("Updating…");
    expect(updateGoose).toBeDisabled();
    expect(updateGoose).toHaveTextContent("Updating…");
    expect(wireWrites()).toEqual([
      { method: "POST", path: "/api/acp/registry/gemini/update" },
      { method: "POST", path: "/api/acp/registry/goose/update" },
    ]);

    // First fails: Gemini unlocks with row alert; Goose stays locked.
    act(() => heldGemini.release());
    await waitFor(() => expect(getButton("Update Gemini CLI")).toBeEnabled());
    const table = screen.getByRole("table", { name: "ACP registry" });
    const geminiRow = within(table).getByText("Gemini CLI", { selector: ".name" }).closest("[role=row]") as HTMLElement;
    const gooseRow = within(table).getByText("Goose", { selector: ".name" }).closest("[role=row]") as HTMLElement;
    expect(within(geminiRow).getByRole("alert")).toHaveTextContent("Couldn't update Gemini CLI. Archive download timed out.");
    expect(within(gooseRow).queryByRole("alert")).toBeNull();
    expect(getButton("Update Goose")).toBeDisabled();
    expect(getButton("Update Goose")).toHaveAttribute("aria-busy", "true");

    act(() => heldGoose.release());
    await waitFor(() => expect(getButton("Update Goose")).toBeEnabled());
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Goose updated");

    // Second-then-first order + external useEngineUpdates isolation.
    mock.fail("/api/acp/registry/goose/update", 1, 500, "update_failed", "Checksum mismatch.", "POST");
    const heldGemini2 = holdFetch("POST", "/api/acp/registry/gemini/update", { times: 1 });
    const heldGoose2 = holdFetch("POST", "/api/acp/registry/goose/update", { times: 1 });

    await user.click(getButton("Update Gemini CLI"));
    await user.click(getButton("Update Goose"));
    await waitFor(() => expect(getButton("Update Goose")).toHaveAttribute("aria-busy", "true"));

    act(() => heldGoose2.release());
    await waitFor(() => expect(getButton("Update Goose")).toBeEnabled());
    expect(within(gooseRow).getByRole("alert")).toHaveTextContent("Couldn't update Goose. Checksum mismatch.");
    expect(getButton("Update Gemini CLI")).toBeDisabled();

    act(() => heldGemini2.release());
    await waitFor(() => expect(getButton("Update Gemini CLI")).toBeEnabled());

    // External useEngineUpdates lock on gemini + local update on goose stay independent.
    const heldGoose3 = holdFetch("POST", "/api/acp/registry/goose/update", { times: 1 });
    act(() => useEngineUpdates.getState().apply({ kind: "started", engine: "gemini", command: "npx @google/gemini-cli" }));
    expect(getButton("Update Gemini CLI")).toBeDisabled();
    expect(getButton("Update Goose")).toBeEnabled();

    await user.click(getButton("Update Goose"));
    await waitFor(() => expect(getButton("Update Goose")).toHaveAttribute("aria-busy", "true"));
    fireEvent.click(getButton("Update Gemini CLI"));
    expect(wireWrites()).toEqual([{ method: "POST", path: "/api/acp/registry/goose/update" }]);

    act(() => useEngineUpdates.getState().apply({ kind: "finished", engine: "gemini", version: "0.31.0", error: null }));
    expect(getButton("Update Gemini CLI")).toBeEnabled();
    expect(getButton("Update Goose")).toBeDisabled();

    act(() => heldGoose3.release());
    await waitFor(() => expect(getButton("Update Goose")).toBeEnabled());
  });

  it("locks Remove… during active or external updates, guards open ConfirmDialog, and keeps Remove… enabled offline", async () => {
    const user = userEvent.setup();
    await setupTwoUpdatableEntries();
    const heldGemini = holdFetch("POST", "/api/acp/registry/gemini/update", { times: 1 });

    render(<AcpRegistryView onBack={() => undefined} />);
    await screen.findByRole("button", { name: "Update Gemini CLI" });

    // Local update disables Remove Gemini CLI while idle Remove Goose stays enabled.
    await user.click(getButton("Update Gemini CLI"));
    await waitFor(() => expect(getButton("Update Gemini CLI")).toHaveAttribute("aria-busy", "true"));
    expect(getButton("Remove Gemini CLI")).toBeDisabled();
    expect(getButton("Remove Goose")).toBeEnabled();

    act(() => heldGemini.release());
    await waitFor(() => expect(getButton("Remove Gemini CLI")).toBeEnabled());

    // Offline alone keeps Remove… enabled (UX-688).
    act(() => useConnection.setState({ offline: true }));
    expect(getButton("Remove Gemini CLI")).toBeEnabled();
    act(() => useConnection.setState({ offline: false }));

    // Open ConfirmDialog while idle, then start external update before confirm: blocks DELETE.
    await user.click(getButton("Remove Gemini CLI"));
    const dialog = await screen.findByRole("dialog", { name: "Remove Gemini CLI?" });
    const confirmRemove = within(dialog).getByRole("button", { name: "Remove" });

    act(() => {
      useEngineUpdates.getState().apply({ kind: "started", engine: "gemini", command: "npx @google/gemini-cli" });
      fireEvent.click(confirmRemove);
    });

    await waitFor(() => expect(confirmRemove).toBeDisabled());
    expect(wireWrites().filter((call) => call.method === "DELETE")).toEqual([]);
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(/updating/i);

    act(() => useEngineUpdates.getState().apply({ kind: "finished", engine: "gemini", version: "0.31.0", error: null }));
    await waitFor(() => expect(confirmRemove).toBeEnabled());
  });

  it("ignores post-unmount settlement of held install and update requests without toasts or React warnings", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    await setupTwoUpdatableEntries();
    stubRegistryEntries([
      { id: "gemini", name: "Gemini CLI", version: "0.31.0", description: "Google", installable: ["npx"], engine: "gemini" },
      { id: "kimi", name: "Kimi Code", version: "1.0.0", description: "Moonshot", installable: ["binary"], engine: null },
    ]);
    mock.fail("/api/acp/registry/kimi", 1, 500, "install_failed", "Failed after unmount.", "POST");
    const heldKimi = holdFetch("POST", "/api/acp/registry/kimi", { times: 1 });
    const heldGemini = holdFetch("POST", "/api/acp/registry/gemini/update", { times: 1 });

    const view = render(<AcpRegistryView onBack={() => undefined} />);
    const installKimi = await screen.findByRole("button", { name: "Install Kimi Code" });
    const updateGemini = getButton("Update Gemini CLI");

    fireEvent.click(installKimi);
    fireEvent.click(updateGemini);
    view.unmount();

    await act(async () => {
      heldKimi.release();
      heldGemini.release();
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    });

    expect(useUi.getState().toasts).toEqual([]);
    expect(errorSpy).not.toHaveBeenCalled();
  });
});
