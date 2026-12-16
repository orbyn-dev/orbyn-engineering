import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { wire, wireWrites } from "../../../../wire.test-support";
import { ProvidersSection } from "../Providers";

/** provider-config, provider-config-conflict: real config ownership read/preview/write/reset and the 409 conflict state. */
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  mock.reset("providers");
  useConnection.setState({ offline: false });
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

/** Writes only: preference queries are POST reads and are not mutations. */
const writes = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query"));

describe("config ownership and conflict", () => {
  it("provider-config: reads Codex's supported profile, previews a managed-key edit, writes atomically and resets", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByText("Ownership is an explicit choice")).toBeVisible();
    const orbyn = screen.getByRole("radio", { name: /Orbyn-only defaults/ });
    const edit = screen.getByRole("radio", { name: /Edit supported profile/ });
    expect(orbyn).toBeChecked();
    expect(edit).not.toBeChecked();
    await waitFor(() => expect(screen.getAllByText("Orbyn defaults + profile work").length).toBeGreaterThan(0));
    expect(screen.getAllByText("~/.codex/config.toml").length).toBeGreaterThan(0);
    // Effective configuration comes from the service's read; unknown fields and comments are never echoed.
    const table = await screen.findByRole("table", { name: "Effective configuration" });
    const row = (key: string) => within(table).getByText(key, { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(row("Model")).getAllByText("gpt-6-mini").length).toBeGreaterThan(0);
    expect(within(row("Model")).getByText("Active profile")).toBeVisible();
    expect(within(row("Model")).getByText("gpt-6-astra")).toBeVisible();
    expect(screen.getByText("Active profile work overrides base values")).toBeVisible();
    expect(screen.getByText("None reported")).toBeVisible();
    // Orbyn-only view writes nothing and offers no preview.
    expect(screen.queryByRole("button", { name: "Preview changes" })).toBeNull();
    expect(writes()).toEqual([]);

    // Edit supported profile: the draft starts at the profile-file value; a preview writes nothing.
    await user.click(edit);
    const model = await screen.findByRole("textbox", { name: "Model value" });
    expect(model).toHaveValue("gpt-6-mini");
    await user.clear(model);
    await user.type(model, "gpt-6-max");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const preview = await screen.findByRole("table", { name: "Preview changes" });
    const change = within(preview).getByText("Model", { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(change).getAllByText("gpt-6-mini").length).toBeGreaterThan(0);
    expect(within(change).getAllByText("gpt-6-max").length).toBeGreaterThan(0);
    expect(screen.getByText("Comments preserved")).toBeVisible();
    expect(screen.getByText("Unknown fields preserved")).toBeVisible();
    // Preview is a POST read: no write (PUT/reset) has been sent.
    expect(wireWrites().filter((call) => call.path.includes("/config") && call.path !== "/api/engines/codex/config/preview")).toEqual([]);

    // Apply: one PUT carrying the preview's generation; the view is replaced by the service's answer.
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    await waitFor(() => expect(screen.getByText("Written · 1 change")).toBeVisible());
    expect(screen.getByText(/Prior generation: sha256:codex-7f3a/)).toBeVisible();
    const applied = wireWrites().find((call) => call.method === "PUT" && call.path === "/api/engines/codex/config");
    expect(applied?.body).toEqual({ edits: [{ key: "model", value: "gpt-6-max" }], expected_generation: "sha256:codex-7f3a" });
    const after = await screen.findByRole("table", { name: "Effective configuration" });
    await waitFor(() => expect(within(after).getAllByText("gpt-6-max").length).toBeGreaterThan(0));

    // Reset returns every managed key to the Orbyn default in a confirmed reset call.
    await user.click(screen.getByRole("button", { name: "Reset to Orbyn defaults" }));
    const confirm = await screen.findByRole("dialog", { name: "Reset managed keys to Orbyn defaults?" });
    await user.click(within(confirm).getByRole("button", { name: "Reset managed keys" }));
    await waitFor(() => expect(screen.getByText("Managed keys reset to Orbyn defaults")).toBeVisible());
    const reset = wireWrites().find((call) => call.method === "POST" && call.path === "/api/engines/codex/config/reset");
    expect(reset?.body).toEqual({ expected_generation: "sha256:codex-2b" });
    const resetTable = await screen.findByRole("table", { name: "Effective configuration" });
    expect(within(resetTable).getAllByText("gpt-6-astra").length).toBeGreaterThan(0);
    expect(within(resetTable).getAllByText("Orbyn default").length).toBeGreaterThan(0);
  });

  it("provider-config: unsupported providers say so and offer their native configuration without writing", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "OpenCode");
    await openTab(user, "Config");
    expect(await screen.findByText("Orbyn-only defaults are in effect; this provider's profile is not edited")).toBeVisible();
    expect(screen.getByText(/OpenCode keeps its configuration in its own JSON profile/)).toBeVisible();
    expect(screen.getByText(/Open native configuration:/)).toBeVisible();
    expect(screen.getAllByText(/~\/\.config\/opencode\/opencode\.json/).length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: "Preview changes" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Reset to Orbyn defaults" })).toBeDisabled();
    expect(wireWrites().filter((call) => call.path.includes("/config"))).toEqual([]);
    expect(wire().some((call) => call.path === "/api/engines/opencode/config")).toBe(true);

    // DeepSeek's bundled profile cannot be reopened natively: the reason names the bundled runtime.
    await user.click(within(screen.getByRole("navigation", { name: "Providers" })).getByRole("button", { name: "All providers" }));
    await openProvider(user, "DeepSeek Harness");
    await openTab(user, "Config");
    expect(await screen.findByText(/runs from Orbyn's bundled runtime/)).toBeVisible();
    expect(screen.getByText("There is no separate native configuration file to open for this provider.")).toBeVisible();
  });

  it("provider-config: Antigravity's own setup keeps profile ownership; no profile read is attempted", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Antigravity");
    await openTab(user, "Config");
    expect(await screen.findByText(/Antigravity keeps its own configuration and sign-in settings/)).toBeVisible();
    expect(wire().some((call) => call.path === "/api/engines/antigravity/config")).toBe(false);
    expect(writes()).toEqual([]);
  });

  it("provider-config-conflict: a 409 keeps the preview beside the disk version and writes nothing until re-read", async () => {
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

    expect(await screen.findByText(/~\/\.codex\/config\.toml changed on disk/)).toBeVisible();
    expect(screen.getByText("Conflict: model differs")).toBeVisible();
    expect(screen.getByText("Not written")).toBeVisible();
    expect(screen.getByText("On disk · sha256:codex-disk")).toBeVisible();
    expect(screen.getByText("Your preview · not written")).toBeVisible();
    expect(screen.getByText(/model = "gpt-6-mini"/)).toBeVisible();
    expect(screen.getByText(/model = "gpt-6-max"/)).toBeVisible();
    expect(screen.getByText("None yet")).toBeVisible();
    // Another Orbyn window wrote and captured the snapshot the view read; the conflict row offers Restore over the disk generation.
    expect(screen.getByText("Previous version · restore available after Re-read")).toBeVisible();
    expect(screen.getAllByText(/restores over generation sha256:codex-disk/).length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: "Restore previous version" })).toBeEnabled();
    // Only the refused PUT went out; nothing was written.
    expect(wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/engines/codex/config")).toHaveLength(1);
    expect(wireWrites().some((call) => call.method === "POST" && call.path === "/api/engines/codex/config/reset")).toBe(false);

    // Re-read and compare prepares the same preview against the disk generation; nothing is written yet.
    await user.click(screen.getByRole("button", { name: "Re-read and compare" }));
    expect(await screen.findByRole("table", { name: "Preview changes" })).toBeVisible();
    expect(screen.queryByText("Conflict: model differs")).toBeNull();
    expect(wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/engines/codex/config")).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    await waitFor(() => expect(screen.getByText("Written · 1 change")).toBeVisible());
    const writes = wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/engines/codex/config");
    expect(writes).toHaveLength(2);
    expect((writes[1]?.body as { expected_generation?: string }).expected_generation).toBe("sha256:codex-disk");
  });

  it("provider-config-conflict: Keep my version re-reads before writing and names the fresh generation", async () => {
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

    await user.click(screen.getByRole("button", { name: "Keep my version" }));
    await waitFor(() => expect(screen.getByText("Your version was written · 1 change")).toBeVisible());
    const writes = wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/engines/codex/config");
    expect(writes).toHaveLength(2);
    expect((writes[1]?.body as { expected_generation?: string }).expected_generation).toBe("sha256:codex-disk");
    expect(wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/settings/preferences")).toEqual([]);
    const after = await screen.findByRole("table", { name: "Effective configuration" });
    await waitFor(() => expect(within(after).getAllByText("gpt-6-max").length).toBeGreaterThan(0));
  });

  it("provider-config-conflict: a conflict is transient across leaving and returning; the unsent edit stays", async () => {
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

    await user.click(within(screen.getByRole("navigation", { name: "Providers" })).getByRole("button", { name: "All providers" }));
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByText("Ownership is an explicit choice")).toBeVisible();
    // The unsent edit stays, but the stale conflict and its preview from the previous mount do not.
    expect(await screen.findByRole("textbox", { name: "Model value" })).toHaveValue("gpt-6-max");
    expect(screen.queryByText("Conflict: model differs")).toBeNull();
    expect(screen.queryByText(/changed on disk/)).toBeNull();
    expect(screen.queryByText("Not written")).toBeNull();
    expect(screen.queryByRole("table", { name: "Preview changes" })).toBeNull();
  });

  it("provider-config: a write notice is transient and not restored after leaving the provider", async () => {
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
    expect(await screen.findByText("Written · 1 change")).toBeVisible();

    await user.click(within(screen.getByRole("navigation", { name: "Providers" })).getByRole("button", { name: "All providers" }));
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByText("Ownership is an explicit choice")).toBeVisible();
    expect(screen.queryByText("Written · 1 change")).toBeNull();
    expect(screen.queryByText(/Prior generation:/)).toBeNull();
    expect(screen.queryByRole("table", { name: "Preview changes" })).toBeNull();
  });

});
