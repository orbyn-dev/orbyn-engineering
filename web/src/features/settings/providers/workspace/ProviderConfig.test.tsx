import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { useWorkspace } from "../../../../product/state/workspace";
import { wire, wireWrites } from "../../../../wire.test-support";
import { ProvidersSection } from "../Providers";
import { installProvidersMockLifecycle, mutationWrites as writes, openProvider, openWorkspaceTab as openTab } from "./tests/test-support";

/** provider-config, provider-config-conflict: real config ownership read/preview/write/reset and the 409 conflict state. */
const mock = installProvidersMockLifecycle();

describe("config ownership and conflict", () => {
  it("provider-config: reads Codex's supported profile, previews a managed-key edit, writes atomically and resets", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    const orbyn = await screen.findByRole("radio", { name: /Orbyn-only defaults/ });
    // W10 base Codex is shared: the shared warning and no-local note are shown without changing existing editor behaviour.
    expect(screen.getByText("This is the shared Codex config used by Codex connections without their own isolated home. Edits here can change those other connections.")).toBeVisible();
    expect(screen.getByText("No local admin file", { selector: "b" })).toBeVisible();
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

    // DeepSeek is a standard external CLI with no editable profile: Orbyn says so and points to its own config.
    await user.click(screen.getByRole("button", { name: "All providers" }));
    await openProvider(user, "DeepSeek Harness");
    await openTab(user, "Config");
    expect(await screen.findByText(/Orbyn does not edit DeepSeek Harness's configuration yet/)).toBeVisible();
    expect(screen.getByText(/Open native configuration:/)).toBeVisible();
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
    const apply = screen.getByRole("button", { name: "Apply changes" });
    apply.focus();
    await user.keyboard("{Enter}");

    // UX-555: conflict warning is announced via role="alert" and focus moves to primary recovery control.
    const conflictAlert = await screen.findByRole("alert");
    expect(within(conflictAlert).getByText(/~\/\.codex\/config\.toml changed on disk/)).toBeVisible();
    await waitFor(() => expect(screen.getByRole("button", { name: "Re-read and compare" })).toHaveFocus());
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

    await user.click(screen.getByRole("button", { name: "All providers" }));
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByRole("radio", { name: /Orbyn-only defaults/ })).toBeVisible();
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

    await user.click(screen.getByRole("button", { name: "All providers" }));
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByRole("radio", { name: /Orbyn-only defaults/ })).toBeVisible();
    expect(screen.queryByText("Written · 1 change")).toBeNull();
    expect(screen.queryByText(/Prior generation:/)).toBeNull();
    expect(screen.queryByRole("table", { name: "Preview changes" })).toBeNull();
  });

  it("provider-config-ownership: shared warning + per-key admin lock; preview/reset never bypass the lock", async () => {
    mock.reset("providers-codex-ownership");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByRole("heading", { name: /^Codex/ })).toBeVisible();
    expect(document.querySelector(".pw-config")).toHaveAttribute("data-config-ownership", "shared");
    expect(screen.getByText("This is the shared Codex config used by Codex connections without their own isolated home. Edits here can change those other connections.")).toBeVisible();
    expect(screen.getByText(/Codex admin requirements lock model\. Orbyn cannot change it here\./)).toBeVisible();
    // Plain user facts (no raw field names); no no-local note while a local admin file exists.
    expect(screen.getByText("Yes — used by Codex connections without an isolated home")).toBeVisible();
    expect(screen.getByText("No — this connection uses the shared Codex config")).toBeVisible();
    expect(screen.getByText("No — unlocked managed keys can be edited; locked keys are never written")).toBeVisible();
    expect(screen.getByText("Codex admin requirements lock model, approval_policy, sandbox_mode; reasoning effort stays editable")).toBeVisible();
    expect(screen.queryByText("No local admin file")).toBeNull();
    // Backend notes are shown as plain text (markdown backticks stripped).
    expect(screen.getByText(/Codex admin requirements set new-thread defaults: model gpt-6-astra, reasoning effort high; explicit profile values override them, so these keys stay editable\./)).toBeVisible();
    expect(screen.getByText("Cloud-managed or macOS MDM requirements", { selector: "b" })).toBeVisible();
    expect((document.querySelector(".pw-config")?.textContent ?? "").replaceAll("`mcp_servers`", "")).not.toContain("`");

    // Edit: model is disabled with locked_by + reason; reasoning effort stays editable.
    await user.click(screen.getByRole("radio", { name: /Edit supported profile/ }));
    const model = await screen.findByRole("textbox", { name: "Model value" });
    const effort = screen.getByRole("textbox", { name: "Reasoning effort value" });
    expect(model).toBeDisabled();
    expect(effort).toBeEnabled();
    expect(model).toHaveValue("gpt-6-mini");
    expect(await screen.findByRole("combobox", { name: "Approval policy value" })).toBeDisabled();
    expect(screen.getByRole("combobox", { name: "Sandbox mode value" })).toBeDisabled();
    const modelField = model.closest("[data-config-key=\"model\"]") as HTMLElement;
    expect(modelField).toHaveAttribute("data-editable", "false");
    expect(modelField).toHaveAttribute("data-locked-by", "Codex admin requirements");
    expect(modelField).toHaveAttribute("data-locked-value", "gpt-6-mini");
    expect(screen.getByText(/Locked by Codex admin requirements · Codex admin requirements lock model/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Preview changes" })).toHaveAttribute("data-config-preview", "true");
    expect(writes()).toEqual([]);

    // Preview + apply only the editable key; the locked model is never written.
    await user.clear(effort);
    await user.type(effort, "high");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const preview = await screen.findByRole("table", { name: "Preview changes" });
    expect(within(preview).getAllByText("Reasoning effort", { selector: "b" }).length).toBe(1);
    expect(within(preview).queryByText("Model", { selector: "b" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    expect(await screen.findByText("Written · 1 change")).toBeVisible();
    const put = wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/engines/codex/config");
    expect(put).toHaveLength(1);
    expect(put[0]?.body).toEqual({ edits: [{ key: "model_reasoning_effort", value: "high" }], expected_generation: "sha256:codex-7f3a" });

    // UX-558: Reset is disabled when scalar managed keys are admin-locked, with a clear reason, while server still enforces 409 config_locked.
    const resetBtn = screen.getByRole("button", { name: "Reset to Orbyn defaults" });
    expect(resetBtn).toBeDisabled();
    expect(resetBtn).toHaveAttribute("aria-describedby", "pw-config-reset-reason");
    expect(screen.getByText(/Reset is unavailable because Codex admin requirements lock model, approval_policy, sandbox_mode\. Edit unlocked keys individually instead\./)).toBeVisible();
    const serverRefusal = mock.handle("POST", "/api/engines/codex/config/reset", { expected_generation: "sha256:codex-2b" });
    expect(serverRefusal.status).toBe(409);
    expect(JSON.stringify(serverRefusal.body)).toContain("config_locked");
    expect(wireWrites().filter((call) => call.method === "POST" && call.path === "/api/engines/codex/config/reset")).toHaveLength(0);
    expect(wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/engines/codex/config")).toHaveLength(1);
  });

  it("provider-config-ownership-readonly: unreadable admin requirements are read-only with no edit or save affordance", async () => {
    mock.reset("providers-codex-ownership-readonly");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByText("Codex admin requirements exist but could not be read, so Orbyn cannot tell whether they lock these values. Edits are refused until they can be read.")).toBeVisible();
    expect(document.querySelector(".pw-config")).toHaveAttribute("data-config-ownership", "readonly");
    expect(screen.getByText("This is the shared Codex config used by Codex connections without their own isolated home. Edits here can change those other connections.")).toBeVisible();
    expect(screen.getByText("Yes — edits are refused; all managed keys are non-editable")).toBeVisible();
    expect(screen.getByText("Unknown — admin requirements exist but could not be read")).toBeVisible();
    expect(screen.getByText("Blocked — admin requirements could not be read; nothing is written")).toBeVisible();
    expect(screen.getByText("Not applied while admin requirements are unreadable")).toBeVisible();
    expect(screen.getByText("Cloud-managed or macOS MDM requirements", { selector: "b" })).toBeVisible();
    expect(screen.queryByText("No local admin file")).toBeNull();
    // No ownership radio, Edit, Apply, Preview or Reset in this view; both managed inputs are disabled.
    expect(screen.queryByRole("radio", { name: /Orbyn-only defaults/ })).toBeNull();
    expect(screen.queryByRole("radio", { name: /Edit supported profile/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Edit supported profile" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Preview changes" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Reset to Orbyn defaults" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Apply changes" })).toBeNull();
    expect(screen.getByRole("textbox", { name: "Model value" })).toBeDisabled();
    expect(screen.getByRole("textbox", { name: "Reasoning effort value" })).toBeDisabled();
    expect(document.querySelector("[data-config-key=\"model\"]")).toHaveAttribute("data-editable", "false");
    expect(document.querySelector("[data-config-key=\"model_reasoning_effort\"]")).toHaveAttribute("data-editable", "false");
    expect(screen.getByText(/Read-only here: every managed key is non-editable in this view/)).toBeVisible();
    expect(writes()).toEqual([]);
  });

  it("provider-config-ownership-fallback: shared fallback is read-only with no isolation claim and no controls", async () => {
    mock.reset("providers-codex-ownership-fallback");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByText("This connection's own Codex home could not be isolated; this is the shared Codex config, so Orbyn will not edit it here to avoid changing other Codex connections.")).toBeVisible();
    expect(document.querySelector(".pw-config")).toHaveAttribute("data-config-ownership", "fallback");
    expect(screen.getByText("Shared fallback · read-only", { selector: "b" })).toBeVisible();
    expect(screen.getByText("Yes — this is the shared Codex config")).toBeVisible();
    expect(screen.getByText("No — this connection's own Codex home could not be isolated")).toBeVisible();
    expect(screen.getByText("None reported")).toBeVisible();
    expect(screen.getByText("Yes — edits are refused; all managed keys are non-editable")).toBeVisible();
    expect(screen.getByText("Blocked — read-only shared config; nothing is written")).toBeVisible();
    expect(screen.queryByText("Isolated Codex home", { selector: "b" })).toBeNull();
    expect(screen.queryByText("No local admin file")).toBeNull();
    expect(screen.queryByRole("radio")).toBeNull();
    expect(screen.queryByRole("button", { name: "Preview changes" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Reset to Orbyn defaults" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Edit supported profile" })).toBeNull();
    expect(screen.getByRole("textbox", { name: "Model value" })).toBeDisabled();
    expect(screen.getByRole("textbox", { name: "Reasoning effort value" })).toBeDisabled();
    expect(writes()).toEqual([]);
  });

  it("provider-config-ownership-isolated: isolated home shows the note, no shared warning, and edits normally", async () => {
    mock.reset("providers-codex-ownership-isolated");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByText("This connection has its own isolated Codex home; edits here do not change the shared Codex config or other Codex connections.")).toBeVisible();
    expect(document.querySelector(".pw-config")).toHaveAttribute("data-config-ownership", "isolated");
    expect(screen.queryByText("Shared Codex config", { selector: "b" })).toBeNull();
    expect(screen.queryByText("Shared fallback · read-only")).toBeNull();
    expect(screen.getByText("No local admin file", { selector: "b" })).toBeVisible();
    expect(screen.getByText("No — this connection has its own isolated Codex home")).toBeVisible();
    expect(screen.getByText("Yes — edits here do not change the shared Codex config")).toBeVisible();
    expect(screen.getByText("No — unlocked managed keys can be edited; locked keys are never written")).toBeVisible();
    expect(screen.getByRole("radio", { name: /Edit supported profile/ })).toBeVisible();
    await user.click(screen.getByRole("radio", { name: /Edit supported profile/ }));
    const model = await screen.findByRole("textbox", { name: "Model value" });
    expect(model).toBeEnabled();
    await user.clear(model);
    await user.type(model, "gpt-6-max");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "Preview changes" });
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    expect(await screen.findByText("Written · 1 change")).toBeVisible();
    const put = wireWrites().find((call) => call.method === "PUT" && call.path === "/api/engines/codex/config");
    expect(put?.body).toEqual({ edits: [{ key: "model", value: "gpt-6-max" }], expected_generation: "sha256:codex-work-7f3a" });
    expect(await screen.findByRole("textbox", { name: "Model value" })).toHaveValue("gpt-6-max");
  });

  it("provider-config-ownership-stale: a stale save gets 409 config_read_only, surfaces the reason, reloads as read-only and writes nothing", async () => {
    mock.reset("providers-codex-ownership-stale");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    await user.click(await screen.findByRole("radio", { name: /Edit supported profile/ }));
    const effort = await screen.findByRole("textbox", { name: "Reasoning effort value" });
    await user.clear(effort);
    await user.type(effort, "high");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "Preview changes" });
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    expect(await screen.findByText("Read-only · nothing was written")).toBeVisible();
    expect(screen.getAllByText(/This connection's own Codex home could not be isolated/).length).toBeGreaterThan(0);
    await waitFor(() => expect(document.querySelector(".pw-config")).toHaveAttribute("data-config-ownership", "fallback"));
    expect(screen.getByRole("textbox", { name: "Reasoning effort value" })).toBeDisabled();
    expect(screen.queryByRole("button", { name: "Apply changes" })).toBeNull();
    expect(wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/engines/codex/config")).toHaveLength(1);
    // The refused write changed nothing; the re-read view is the read-only fallback.
    const after = await wire().filter((call) => call.method === "GET" && call.path === "/api/engines/codex/config");
    expect(after.length).toBeGreaterThanOrEqual(2);
  });

  it("provider-config: Claude's existing config editor is unchanged (no Codex ownership callouts)", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Claude Code");
    await openTab(user, "Config");
    expect(await screen.findByRole("radio", { name: /Orbyn-only defaults/ })).toBeVisible();
    expect(document.querySelector(".pw-config")).not.toHaveAttribute("data-config-ownership");
    expect(screen.queryByText("Shared Codex config", { selector: "b" })).toBeNull();
    expect(screen.queryByText("No local admin file")).toBeNull();
    expect(screen.queryByText("Codex admin requirements", { exact: false })).toBeNull();
    await user.click(await screen.findByRole("radio", { name: /Edit supported profile/ }));
    expect(await screen.findByRole("textbox", { name: "Model value" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Preview changes" })).toBeVisible();
    expect(writes()).toEqual([]);
  });

  it("UX-158: read-only profiles name the blocking reason instead of promising preview and validate", async () => {
    for (const [scenario, expectedSummary, expectedCompatibility] of [
      ["providers-codex-ownership-readonly", "Read-only · admin requirements unreadable", "Supported TOML · read-only (admin requirements unreadable)"],
      ["providers-codex-ownership-fallback", "Read-only · shared config fallback", "Supported TOML · read-only (shared config fallback)"],
    ] as const) {
      mock.reset(scenario);
      await useWorkspace.getState().refreshEngines();
      const user = userEvent.setup();
      const { unmount } = render(<ProvidersSection />);
      await openProvider(user, "Codex");
      await openTab(user, "Config");
      expect(await screen.findByText(expectedSummary)).toBeVisible();
      expect(screen.getByText(expectedCompatibility)).toBeVisible();
      expect(screen.queryByText(/preview and validate available/i)).toBeNull();
      unmount();
    }

    // An editable supported profile still offers preview and validate.
    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByText("Supported profile · preview and validate available")).toBeVisible();
  });

  it("UX-159: Read-only fact describes unlocked managed keys in mixed/editable profiles and non-editable managed keys when locked", async () => {
    // Mixed profile: unlocked managed keys are described and enabled, locked keys are disabled.
    mock.reset("providers-codex-ownership");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    const { unmount } = render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByText("No — unlocked managed keys can be edited; locked keys are never written")).toBeVisible();
    expect(screen.queryByText(/unmanaged keys can be edited/i)).toBeNull();
    unmount();

    // Read-only profile: all managed keys are non-editable.
    mock.reset("providers-codex-ownership-readonly");
    await useWorkspace.getState().refreshEngines();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByText("Yes — edits are refused; all managed keys are non-editable")).toBeVisible();
  });

  it("UX-167: Preview changes labels each cell for narrow stacked layout so Effective before/after stay visible without horizontal scroll", async () => {
    mock.reset("providers-codex-ownership-isolated");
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
    const previewTable = await screen.findByRole("table", { name: "Preview changes" });
    expect(previewTable).toHaveClass("pw-preview-table");
    const cells = within(previewTable).getAllByRole("cell");
    expect(cells.map((cell) => cell.getAttribute("data-label"))).toEqual([
      "Profile before",
      "Profile after",
      "Effective before",
      "Effective after",
    ]);
    const css = readFileSync(join(import.meta.dirname, "providerAreas.css"), "utf8");
    expect(css).toMatch(/@container\s*\(max-width:\s*640px\)/);
    expect(css).toMatch(/\.pw-table-wrap:has\(\.pw-preview-table\)\s*\{[^}]*overflow-x:\s*visible;/);
    expect(css).toMatch(/\.pw-table\.pw-preview-table\s+tbody\s+td::before\s*\{[^}]*content:\s*attr\(data-label\);/);
  });

  it("UX-555/UX-558: Reset stays disabled when locked, mid-flow server locks refuse, and Reset conflict focuses Re-read and compare", async () => {
    mock.reset("providers-codex-ownership");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    const first = render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByRole("button", { name: "Reset to Orbyn defaults" })).toBeDisabled();
    expect(screen.getByText(/Reset is unavailable because Codex admin requirements lock/)).toBeVisible();
    first.unmount();

    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    const resetBtn = await screen.findByRole("button", { name: "Reset to Orbyn defaults" });
    expect(resetBtn).toBeEnabled();
    await user.click(resetBtn);
    let confirm = await screen.findByRole("dialog", { name: "Reset managed keys to Orbyn defaults?" });
    mock.fail("/api/engines/codex/config/reset", 1, 409, "config_conflict", "The profile changed on disk.", "POST");
    await user.click(within(confirm).getByRole("button", { name: "Reset managed keys" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/changed on disk/);
    await waitFor(() => expect(screen.getByRole("button", { name: "Re-read and compare" })).toHaveFocus());
    await user.click(screen.getByRole("button", { name: "Discard preview" }));

    // Mid-flow policy change: profile loads editable, then admin lock arrives before Reset executes.
    await user.click(await screen.findByRole("button", { name: "Reset to Orbyn defaults" }));
    confirm = await screen.findByRole("dialog", { name: "Reset managed keys to Orbyn defaults?" });
    mock.fail("/api/engines/codex/config/reset", 1, 409, "config_locked", "Codex admin requirements lock `model`. Orbyn cannot change it here.", "POST");
    await user.click(within(confirm).getByRole("button", { name: "Reset managed keys" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Locked key · nothing was written");
  });

});
