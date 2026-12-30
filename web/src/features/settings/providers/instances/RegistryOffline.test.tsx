import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { ProviderList } from "../../../../api/types";
import { forgetKept } from "../../../../lib/keptData";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { holdFetch, wireWrites } from "../../../../wire.test-support";
import { AcpRegistryView } from "../AcpRegistry";
import { AddProviderView } from "../AddEngineView";
import { useEngineUpdates } from "../engineUpdates";

const INITIAL_WORKSPACE = useWorkspace.getState();
const INLINE_CATALOG: ProviderList = {
  providers: [],
  install_commands: {
    antigravity: "curl -fsSL https://example.invalid/install.sh | bash",
  },
};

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

function renderRegistryView(inline: boolean) {
  return render(
    inline ? (
      <AddProviderView
        onBack={() => undefined}
        onOpen={() => undefined}
        catalogOverride={INLINE_CATALOG}
      />
    ) : (
      <AcpRegistryView onBack={() => undefined} />
    ),
  );
}

const getButton = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });

describe("UX-688: Engine registry offline gating across dedicated and inline views", () => {
  it.each([
    { inline: false, label: "dedicated AcpRegistryView" },
    { inline: true, label: "inline AddProviderView" },
  ])(
    "$label disables cached network actions beside the offline banner, sends zero requests on click/Enter, and restores keyboard eligibility on reconnect",
    async ({ inline }) => {
      const user = userEvent.setup();
      renderRegistryView(inline);

      await screen.findByRole("button", { name: "Install Kimi Code" });
      const kimiInstall = getButton("Install Kimi Code");
      const gooseInstall = getButton("Install Goose");
      expect(kimiInstall).toBeEnabled();
      expect(gooseInstall).toBeEnabled();
      expect(screen.queryByText(/you['’]re offline/i)).toBeNull();

      if (inline) {
        expect(getButton("Install Antigravity")).toBeEnabled();
      } else {
        expect(getButton("Update Gemini CLI")).toBeEnabled();
        expect(getButton("Remove Gemini CLI")).toBeEnabled();
      }

      // Synthetic disconnect while cached rows stay mounted.
      act(() => {
        useConnection.setState({ offline: true });
      });

      const banner = screen.getByRole("status");
      expect(banner).toHaveTextContent(/you['’]re offline/i);
      expect(screen.getAllByText("Kimi Code", { selector: ".name" })[0]).toBeVisible();
      expect(screen.getByText("Goose", { selector: ".name" })).toBeVisible();

      expect(getButton("Install Kimi Code")).toBeDisabled();
      expect(getButton("Install Goose")).toBeDisabled();

      if (inline) {
        expect(getButton("Install Antigravity")).toBeDisabled();
      } else {
        expect(getButton("Update Gemini CLI")).toBeDisabled();
        expect(getButton("Remove Gemini CLI")).toBeEnabled();
      }

      // Pointer clicks and Enter key attempts while offline must not focus disabled controls or send requests.
      await user.click(getButton("Install Kimi Code"));
      getButton("Install Kimi Code").focus();
      expect(getButton("Install Kimi Code")).not.toHaveFocus();
      await user.keyboard("{Enter}");

      if (inline) {
        await user.click(getButton("Install Antigravity"));
        getButton("Install Antigravity").focus();
        await user.keyboard("{Enter}");
      } else {
        await user.click(getButton("Update Gemini CLI"));
        getButton("Update Gemini CLI").focus();
        await user.keyboard("{Enter}");
      }
      expect(wireWrites()).toEqual([]);

      // Reconnecting removes the offline banner and restores keyboard/pointer eligibility.
      act(() => {
        useConnection.setState({ offline: false });
      });

      expect(screen.queryByText(/you['’]re offline/i)).toBeNull();
      const restoredKimi = getButton("Install Kimi Code");
      expect(restoredKimi).toBeEnabled();
      expect(getButton("Install Goose")).toBeEnabled();
      if (inline) {
        expect(getButton("Install Antigravity")).toBeEnabled();
      } else {
        expect(getButton("Update Gemini CLI")).toBeEnabled();
      }

      restoredKimi.focus();
      expect(restoredKimi).toHaveFocus();
      await user.keyboard("{Enter}");
      await waitFor(() =>
        expect(wireWrites()).toContainEqual({
          method: "POST",
          path: "/api/acp/registry/kimi",
          body: { distribution: "binary" },
        }),
      );

      if (!inline) {
        await waitFor(() => expect(getButton("Update Gemini CLI")).toBeEnabled());
        const restoredUpdate = getButton("Update Gemini CLI");
        restoredUpdate.focus();
        expect(restoredUpdate).toHaveFocus();
        await user.keyboard("{Enter}");
        await waitFor(() =>
          expect(wireWrites()).toContainEqual({
            method: "POST",
            path: "/api/acp/registry/gemini/update",
          }),
        );
      }
    },
  );

  it("dedicated AcpRegistryView preserves in-flight Install and Update busy locks across disconnect and reconnect", async () => {
    const user = userEvent.setup();
    const heldInstall = holdFetch("POST", "/api/acp/registry/kimi", { times: 1 });
    const heldUpdate = holdFetch("POST", "/api/acp/registry/gemini/update", { times: 1 });
    renderRegistryView(false);

    await screen.findByRole("button", { name: "Install Kimi Code" });
    const kimiInstall = getButton("Install Kimi Code");
    const updateGemini = getButton("Update Gemini CLI");

    await user.click(kimiInstall);
    await waitFor(() => expect(kimiInstall).toHaveAttribute("aria-busy", "true"));
    expect(kimiInstall).toBeDisabled();
    expect(getButton("Install Goose")).toBeEnabled();
    expect(updateGemini).toBeEnabled();

    await user.click(updateGemini);
    await waitFor(() => expect(updateGemini).toHaveAttribute("aria-busy", "true"));
    expect(updateGemini).toBeDisabled();

    // Disconnect while both operations are in flight.
    act(() => {
      useConnection.setState({ offline: true });
    });

    expect(screen.getByRole("status")).toHaveTextContent(/you're offline/i);
    expect(getButton("Install Goose")).toBeDisabled();
    expect(kimiInstall).toBeDisabled();
    expect(updateGemini).toBeDisabled();

    await user.click(getButton("Install Goose"));
    expect(wireWrites()).toEqual([
      { method: "POST", path: "/api/acp/registry/kimi", body: { distribution: "binary" } },
      { method: "POST", path: "/api/acp/registry/gemini/update" },
    ]);

    // Reconnect before the held requests settle: idle rows recover, in-flight rows stay busy-disabled.
    act(() => {
      useConnection.setState({ offline: false });
    });

    expect(screen.queryByText(/you're offline/i)).toBeNull();
    expect(getButton("Install Goose")).toBeEnabled();
    expect(kimiInstall).toBeDisabled();
    expect(kimiInstall).toHaveAttribute("aria-busy", "true");
    expect(updateGemini).toBeDisabled();
    expect(updateGemini).toHaveAttribute("aria-busy", "true");

    act(() => {
      heldInstall.release();
      heldUpdate.release();
    });

    await waitFor(() => {
      expect(getButton("Install Kimi Code")).toBeEnabled();
      expect(getButton("Update Gemini CLI")).toBeEnabled();
    });
    expect(getButton("Install Kimi Code")).not.toHaveAttribute("aria-busy", "true");
    expect(getButton("Update Gemini CLI")).not.toHaveAttribute("aria-busy", "true");
  });

  it("dedicated AcpRegistryView respects external running engine updates across disconnect and reconnect", async () => {
    renderRegistryView(false);
    await screen.findByRole("button", { name: "Update Gemini CLI" });

    act(() => {
      useEngineUpdates.getState().apply({
        kind: "started",
        engine: "gemini",
        command: "npx @google/gemini-cli",
      });
    });

    expect(getButton("Update Gemini CLI")).toBeDisabled();
    expect(getButton("Install Kimi Code")).toBeEnabled();

    act(() => {
      useConnection.setState({ offline: true });
    });
    expect(getButton("Update Gemini CLI")).toBeDisabled();
    expect(getButton("Install Kimi Code")).toBeDisabled();

    act(() => {
      useConnection.setState({ offline: false });
    });
    expect(getButton("Install Kimi Code")).toBeEnabled();
    expect(getButton("Update Gemini CLI")).toBeDisabled();

    act(() => {
      useEngineUpdates.getState().apply({
        kind: "finished",
        engine: "gemini",
        version: "0.31.0",
        error: null,
      });
    });
    expect(getButton("Update Gemini CLI")).toBeEnabled();
  });

  it("inline AddProviderView keeps serialized install lock across disconnect and reconnect until settled", async () => {
    const user = userEvent.setup();
    const heldInstall = holdFetch("POST", "/api/acp/registry/kimi", { times: 1 });
    renderRegistryView(true);

    await screen.findByRole("button", { name: "Install Kimi Code" });
    const kimiInstall = getButton("Install Kimi Code");
    await user.click(kimiInstall);
    await waitFor(() => expect(kimiInstall).toHaveAttribute("aria-busy", "true"));

    expect(kimiInstall).toBeDisabled();
    expect(getButton("Install Goose")).toBeDisabled();
    expect(getButton("Install Antigravity")).toBeDisabled();

    act(() => {
      useConnection.setState({ offline: true });
    });
    expect(screen.getByRole("status")).toHaveTextContent(/you’re offline/i);

    await user.click(getButton("Install Goose"));
    getButton("Install Goose").focus();
    await user.keyboard("{Enter}");
    expect(wireWrites()).toEqual([
      { method: "POST", path: "/api/acp/registry/kimi", body: { distribution: "binary" } },
    ]);

    // Reconnect while Kimi install is still in flight: serialized lock stays active.
    act(() => {
      useConnection.setState({ offline: false });
    });
    expect(screen.queryByText(/you’re offline/i)).toBeNull();
    expect(getButton("Install Kimi Code")).toBeDisabled();
    expect(getButton("Install Goose")).toBeDisabled();
    expect(getButton("Install Antigravity")).toBeDisabled();

    act(() => {
      heldInstall.release();
    });

    await waitFor(() => {
      expect(getButton("Install Goose")).toBeEnabled();
      expect(getButton("Install Antigravity")).toBeEnabled();
    });
    expect(getButton("Install Kimi Code")).toBeEnabled();
  });

  it.each([
    { inline: false, label: "dedicated AcpRegistryView" },
    { inline: true, label: "inline AddProviderView" },
  ])(
    "$label shows cached rows immediately when mounted offline, blocks click/Enter requests, and restores on reconnect",
    async ({ inline }) => {
      const user = userEvent.setup();
      // Populate cached registry data while connected, then unmount.
      const first = renderRegistryView(inline);
      await screen.findByRole("button", { name: "Install Kimi Code" });
      first.unmount();

      // Disconnect and fail background registry refresh while offline so cached rows are relied upon.
      act(() => {
        useConnection.setState({ offline: true });
      });
      mock.fail("/api/acp/registry", 1, 503, "unavailable", "Offline", "GET");

      renderRegistryView(inline);
      await act(async () => {
        await Promise.resolve();
        await Promise.resolve();
      });

      expect(screen.getByRole("status")).toHaveTextContent(/you['’]re offline/i);
      const table = screen.getByRole("table", { name: inline ? "Add provider" : "ACP registry" });
      expect(within(table).getAllByText("Kimi Code", { selector: ".name" })[0]).toBeVisible();

      const kimiInstall = getButton("Install Kimi Code");
      expect(kimiInstall).toBeDisabled();
      await user.click(kimiInstall);
      kimiInstall.focus();
      await user.keyboard("{Enter}");

      if (!inline) {
        const updateGemini = getButton("Update Gemini CLI");
        expect(updateGemini).toBeDisabled();
        await user.click(updateGemini);
        updateGemini.focus();
        await user.keyboard("{Enter}");
      }

      expect(wireWrites()).toEqual([]);

      act(() => {
        useConnection.setState({ offline: false });
      });

      expect(screen.queryByText(/you['’]re offline/i)).toBeNull();
      expect(getButton("Install Kimi Code")).toBeEnabled();
      if (!inline) {
        expect(getButton("Update Gemini CLI")).toBeEnabled();
      }
    },
  );
});
