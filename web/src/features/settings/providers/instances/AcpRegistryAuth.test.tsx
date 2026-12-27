import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import {
  disableAcpAgentProvider,
  listAcpAgentProviders,
  setAcpAgentProvider,
} from "../../api";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { wireWrites } from "../../../../wire.test-support";
import { AcpRegistryView } from "../AcpRegistry";

let mock: MockApi;

beforeEach(async () => {
  mock = installMockFetch();
  useUi.setState({ toasts: [] });
  await useWorkspace.getState().refreshEngines();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("AcpRegistryView: Update and Sign in / Auth panel", () => {
  it("shows Update when a newer registry version exists, calls POST /update, and surfaces errors", async () => {
    const user = userEvent.setup();
    render(<AcpRegistryView onBack={() => undefined} />);

    // Mock Gemini engine is 0.9.2 while registry lists 0.31.0.
    const updateBtn = await screen.findByRole("button", { name: "Update Gemini CLI" });
    expect(updateBtn).toBeVisible();

    await user.click(updateBtn);
    await waitFor(() =>
      expect(wireWrites()).toContainEqual({ method: "POST", path: "/api/acp/registry/gemini/update" }),
    );
    await waitFor(() =>
      expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Gemini CLI updated"),
    );

    // Error path shows inline alert and toast.
    mock.fail("/api/acp/registry/gemini/update", 1, 502, "update_failed", "Archive download timed out.");
    await user.click(screen.getByRole("button", { name: "Update Gemini CLI" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Couldn't update Gemini CLI. Archive download timed out.",
    );
  });

  it("hides Update when the installed version is already current", async () => {
    const current = (useWorkspace.getState().engines.data ?? []).map((engine) =>
      engine.id === "gemini" ? { ...engine, version: "0.31.0" } : engine,
    );
    useWorkspace.setState({ engines: { data: current, error: null, loading: false } });
    render(<AcpRegistryView onBack={() => undefined} />);
    expect(await screen.findByText("Installed · 0.31.0")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Update Gemini CLI" })).toBeNull();
  });

  it("saves env_var secrets write-only: clears input immediately, shows key chip, never echoes value", async () => {
    const user = userEvent.setup();
    render(<AcpRegistryView onBack={() => undefined} />);

    const signInBtn = await screen.findByRole("button", { name: "Sign in for Gemini CLI" });
    expect(signInBtn).toHaveTextContent("Sign in");
    await user.click(signInBtn);
    expect(signInBtn).toHaveAccessibleName("Hide sign in for Gemini CLI");
    expect(signInBtn).toHaveTextContent("Hide sign in");
    const panel = await screen.findByLabelText("Sign in for Gemini CLI");

    const input = await within(panel).findByLabelText("gemini API key");
    expect(input).toHaveAttribute("type", "password");

    const secret = "sk-gemini-never-echo-987654";
    await user.type(input, secret);
    await user.click(within(panel).getByRole("button", { name: "Save" }));

    // Input is cleared immediately and wire request sends tagged env_var vars.
    expect(input).toHaveValue("");
    await waitFor(() =>
      expect(wireWrites()).toContainEqual({
        method: "POST",
        path: "/api/acp/registry/gemini/auth/login",
        body: { type: "env_var", method_id: "env", vars: { GEMINI_API_KEY: secret } },
      }),
    );

    // Saved key name is displayed as a chip; secret value is never present in DOM.
    const chips = await within(panel).findByRole("list", { name: "Saved secret keys" });
    expect(within(chips).getByText("GEMINI_API_KEY")).toBeVisible();
    expect(document.body.textContent).not.toContain(secret);
    expect(useUi.getState().toasts.map((toast) => toast.text).join(" ")).not.toContain(secret);
  });

  it("resolves terminal command via POST /auth/login, runs agent browser sign-in, and logs out", async () => {
    const user = userEvent.setup();
    const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);
    render(<AcpRegistryView onBack={() => undefined} />);

    const signInBtn = await screen.findByRole("button", { name: "Sign in for Gemini CLI" });
    expect(signInBtn).toHaveTextContent("Sign in");
    await user.click(signInBtn);
    expect(signInBtn).toHaveAccessibleName("Hide sign in for Gemini CLI");
    expect(signInBtn).toHaveTextContent("Hide sign in");
    const panel = await screen.findByLabelText("Sign in for Gemini CLI");

    // Terminal method resolves command + args via POST /auth/login with type: "terminal".
    await user.click(await within(panel).findByRole("button", { name: "Show terminal command" }));
    await waitFor(() =>
      expect(wireWrites()).toContainEqual({
        method: "POST",
        path: "/api/acp/registry/gemini/auth/login",
        body: { type: "terminal", method_id: "cli" },
      }),
    );
    expect(await within(panel).findByText("gemini auth login")).toBeVisible();

    // Agent browser OAuth sign-in sends type: "agent".
    await user.click(within(panel).getByRole("button", { name: "Sign in with browser" }));
    await waitFor(() =>
      expect(wireWrites()).toContainEqual({
        method: "POST",
        path: "/api/acp/registry/gemini/auth/login",
        body: { type: "agent", method_id: "oauth" },
      }),
    );

    const authLink = await within(panel).findByRole("link", { name: "https://auth.example.test/acp/gemini" });
    expect(authLink).toHaveAttribute("href", "https://auth.example.test/acp/gemini");
    expect(openSpy).toHaveBeenCalledWith("https://auth.example.test/acp/gemini", "_blank", "noopener,noreferrer");

    // Sign out button appears once authenticated and calls /auth/logout.
    const signOutBtn = await within(panel).findByRole("button", { name: "Sign out of Gemini CLI" });
    await user.click(signOutBtn);
    await waitFor(() =>
      expect(wireWrites()).toContainEqual({
        method: "POST",
        path: "/api/acp/registry/gemini/auth/logout",
      }),
    );
    await waitFor(() =>
      expect(within(panel).queryByRole("button", { name: "Sign out of Gemini CLI" })).toBeNull(),
    );
    expect(within(panel).queryByRole("link", { name: "https://auth.example.test/acp/gemini" })).toBeNull();
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Gemini CLI signed out");
  });

  it("round-trips ACP agent provider list/set/disable endpoints through settings API and mock", async () => {
    const initial = await listAcpAgentProviders("gemini");
    expect(initial.providers).toEqual([]);

    const afterSet = await setAcpAgentProvider("gemini", { provider_id: "google-ai", config: { region: "us" } });
    expect(afterSet.providers).toEqual([
      { id: "google-ai", name: "google-ai", enabled: true, configured: true },
    ]);

    const afterDisable = await disableAcpAgentProvider("gemini", { provider_id: "google-ai" });
    expect(afterDisable.providers).toEqual([
      { id: "google-ai", name: "google-ai", enabled: false, configured: true },
    ]);
  });
});
