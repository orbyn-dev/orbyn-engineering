import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { wireWrites } from "../../../../../wire.test-support";
import { ProvidersSection } from "../../Providers";

/** Round-27: Codex approval_policy/sandbox_mode editing in Config through the existing ownership preview → apply → restore flow; MCP editing is deferred. */
let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ offline: false });
});
afterEach(() => {
  useConnection.setState({ offline: false });
});
const mutations = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query") && !call.path.endsWith("/config/preview"));
const configPuts = () => wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/engines/codex/config");
const previews = () => wireWrites().filter((call) => call.method === "POST" && call.path === "/api/engines/codex/config/preview");
const restores = () => wireWrites().filter((call) => call.method === "POST" && call.path === "/api/engines/codex/config/restore");

async function openConfig(scenario: string, edit = true) {
  mock.reset(scenario as never);
  await useWorkspace.getState().refreshEngines();
  const user = userEvent.setup();
  render(<ProvidersSection />);
  const table = await screen.findByRole("table", { name: "Providers" });
  await user.click(within(table).getByRole("button", { name: "Open Codex" }));
  await screen.findByRole("heading", { level: 2, name: "Codex" });
  await user.click(await screen.findByRole("tab", { name: "Advanced" }));
  await screen.findByRole("tabpanel");
  if (edit) await user.click(await screen.findByRole("radio", { name: /Edit supported profile/ }));
  return user;
}

describe("Codex permission editing in Config (Round-27)", () => {
  it("renders Approval policy and Sandbox mode as constrained selects and edits them through preview → apply with no write before apply", async () => {
    const user = await openConfig("providers-codex-policy");
    const approval = await screen.findByRole("combobox", { name: "Approval policy value" });
    const sandbox = screen.getByRole("combobox", { name: "Sandbox mode value" });
    expect(within(approval).getAllByRole("option").map((option) => option.getAttribute("value"))).toEqual(["", "untrusted", "on-request", "never"]);
    expect(within(sandbox).getAllByRole("option").map((option) => option.getAttribute("value"))).toEqual(["", "read-only", "workspace-write", "danger-full-access"]);
    expect(approval).toHaveValue("on-request");
    expect(sandbox).toHaveValue("workspace-write");
    const approvalField = approval.closest("[data-config-key=\"approval_policy\"]") as HTMLElement;
    expect(approvalField).toHaveAttribute("data-config-control", "select");
    expect(approvalField).toHaveAttribute("data-config-allowed", "untrusted,on-request,never");
    expect(approvalField).toHaveAttribute("data-editable", "true");
    // Model/effort remain the existing open inputs; no MCP add/edit/remove control exists in this round.
    expect(screen.getByRole("textbox", { name: "Model value" })).toBeEnabled();
    expect(screen.getByRole("textbox", { name: "Reasoning effort value" })).toBeEnabled();
    expect(screen.queryByText(/Write-only; never shown again/i)).toBeNull();
    await user.selectOptions(approval, "never");
    await user.selectOptions(sandbox, "read-only");
    expect(mutations()).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const preview = await screen.findByRole("table", { name: "Preview changes" });
    const approvalRow = within(preview).getByText("Approval policy", { selector: "b" }).closest("tr") as HTMLElement;
    expect(approvalRow).toHaveTextContent("on-request");
    expect(approvalRow).toHaveTextContent("never");
    const sandboxRow = within(preview).getByText("Sandbox mode", { selector: "b" }).closest("tr") as HTMLElement;
    expect(sandboxRow).toHaveTextContent("workspace-write");
    expect(sandboxRow).toHaveTextContent("read-only");
    expect(mutations()).toEqual([]);
    expect(previews()).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    expect(await screen.findByText("Written · 2 changes")).toBeVisible();
    expect(configPuts()).toHaveLength(1);
    expect(configPuts()[0]?.body).toEqual({ edits: [{ key: "approval_policy", value: "never" }, { key: "sandbox_mode", value: "read-only" }], expected_generation: "sha256:codex-7f3a" });
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Approval policy value" })).toHaveValue("never"));
    expect(screen.getByRole("combobox", { name: "Sandbox mode value" })).toHaveValue("read-only");
  });

  it("restores the previous version, including approval/sandbox, through the existing confirm flow", async () => {
    const user = await openConfig("providers-codex-policy-previous");
    expect(await screen.findByRole("combobox", { name: "Approval policy value" })).toHaveValue("on-request");
    expect(screen.getByRole("combobox", { name: "Sandbox mode value" })).toHaveValue("workspace-write");
    expect(mutations()).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Restore previous version" }));
    const dialog = await screen.findByRole("dialog", { name: /^Restore the version from/ });
    expect(restores()).toEqual([]);
    await user.click(within(dialog).getByRole("button", { name: "Restore version" }));
    await waitFor(() => expect(restores()).toHaveLength(1));
    expect(await screen.findByText(/Restored the version from/)).toBeVisible();
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Approval policy value" })).toHaveValue("untrusted"));
    expect(screen.getByRole("combobox", { name: "Sandbox mode value" })).toHaveValue("read-only");
    expect(screen.getByText(/4 managed keys changed back to the snapshot\./)).toBeVisible();
    expect(configPuts()).toEqual([]);
  });

  it("client validation mirrors the allowed-list error, marks the field invalid and blocks Preview until fixed", async () => {
    const user = await openConfig("providers-codex-policy-invalid");
    const approval = await screen.findByRole("combobox", { name: "Approval policy value" });
    expect(approval).toHaveValue("sometimes");
    expect(approval).toHaveAttribute("aria-invalid", "true");
    const error = await screen.findByText("Codex approval_policy must be one of: untrusted, on-request, never.");
    expect(error).toHaveAttribute("role", "alert");
    expect(error.closest("[data-config-key=\"approval_policy\"]")).toHaveAttribute("data-config-validation", "codex-policy");
    expect(screen.getByRole("button", { name: "Preview changes" })).toBeDisabled();
    expect(mutations()).toEqual([]);
    await user.selectOptions(approval, "on-request");
    await waitFor(() => expect(screen.queryByText("Codex approval_policy must be one of: untrusted, on-request, never.")).toBeNull());
    expect(approval).not.toHaveAttribute("aria-invalid");
    expect(screen.getByRole("button", { name: "Preview changes" })).toBeEnabled();
    expect(mutations()).toEqual([]);
  });

  it("surfaces the server 400 invalid_input message in an alert and writes nothing", async () => {
    const user = await openConfig("providers-codex-policy-validation");
    await user.selectOptions(await screen.findByRole("combobox", { name: "Approval policy value" }), "never");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const alert = await screen.findByText("Couldn't preview the change");
    const region = alert.closest("[data-config-error]") as HTMLElement;
    expect(region).toHaveAttribute("role", "alert");
    expect(within(region).getByText("Codex approval_policy must be one of: untrusted, on-request, never.")).toBeVisible();
    expect(screen.queryByRole("table", { name: "Preview changes" })).toBeNull();
    expect(mutations()).toEqual([]);
    expect(previews()).toHaveLength(1);
  });

  it("editable empty config: Not set initially, setting values writes strings, clearing sends null (never empty string)", async () => {
    const user = await openConfig("providers-codex-policy-empty");
    const approval = await screen.findByRole("combobox", { name: "Approval policy value" });
    const sandbox = screen.getByRole("combobox", { name: "Sandbox mode value" });
    expect(approval).toHaveValue("");
    expect(sandbox).toHaveValue("");
    expect(screen.queryByText(/does not exist yet/)).toBeNull();
    await user.selectOptions(approval, "untrusted");
    await user.selectOptions(sandbox, "read-only");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "Preview changes" });
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    await screen.findByText("Written · 2 changes");
    expect(configPuts()[0]?.body).toEqual({ edits: [{ key: "approval_policy", value: "untrusted" }, { key: "sandbox_mode", value: "read-only" }], expected_generation: "sha256:codex-empty" });
    const firstGeneration = JSON.parse(JSON.stringify(configPuts()[0]?.body)).expected_generation;
    // Clearing approval removes the key: value must be null, never "".
    await user.selectOptions(await screen.findByRole("combobox", { name: "Approval policy value" }), "");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "Preview changes" });
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    await waitFor(() => expect(configPuts()).toHaveLength(2));
    const second = configPuts()[1]?.body as { edits: unknown; expected_generation: string };
    expect(second.edits).toEqual([{ key: "approval_policy", value: null }]);
    expect(JSON.stringify(second.edits)).not.toContain("\"\"");
    expect(second.expected_generation).not.toBe(firstGeneration);
  });

  it("editable missing config: shows the creation note and saves with expected_generation absent to create the file", async () => {
    const user = await openConfig("providers-codex-policy-missing");
    expect(await screen.findByText("The profile does not exist yet; saving a value creates it.")).toBeVisible();
    const approval = await screen.findByRole("combobox", { name: "Approval policy value" });
    expect(approval).toBeEnabled();
    expect(approval).toHaveValue("");
    await user.selectOptions(approval, "on-request");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "Preview changes" });
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    expect(await screen.findByText("Written · 1 change")).toBeVisible();
    expect(configPuts()[0]?.body).toEqual({ edits: [{ key: "approval_policy", value: "on-request" }], expected_generation: "absent" });
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Approval policy value" })).toHaveValue("on-request"));
    await waitFor(() => expect(screen.queryByText("The profile does not exist yet; saving a value creates it.")).toBeNull());
  });

  it("admin-locked permissions: selects are disabled with the admin lock value and note; direct edit is refused 409 config_locked; model/effort stay editable", async () => {
    await openConfig("providers-codex-policy-locked");
    const approval = await screen.findByRole("combobox", { name: "Approval policy value" });
    const sandbox = screen.getByRole("combobox", { name: "Sandbox mode value" });
    expect(approval).toBeDisabled();
    expect(sandbox).toBeDisabled();
    expect(approval).toHaveValue("never");
    expect(sandbox).toHaveValue("read-only");
    const approvalField = approval.closest("[data-config-key=\"approval_policy\"]") as HTMLElement;
    expect(approvalField).toHaveAttribute("data-editable", "false");
    expect(approvalField).toHaveAttribute("data-locked-by", "Codex admin requirements");
    expect(approvalField).toHaveAttribute("data-locked-value", "never");
    expect(screen.getByRole("textbox", { name: "Model value" })).toBeEnabled();
    expect(screen.getByRole("textbox", { name: "Reasoning effort value" })).toBeEnabled();
    expect(screen.getAllByText(/Locked by Codex admin requirements/).length).toBeGreaterThan(0);
    expect(mutations()).toEqual([]);
    const refusal = mock.handle("PUT", "/api/engines/codex/config", { edits: [{ key: "approval_policy", value: "on-request" }], expected_generation: "sha256:codex-7f3a" });
    expect(refusal.status).toBe(409);
    expect(JSON.stringify(refusal.body)).toContain("Codex admin requirements lock `approval_policy`. Orbyn cannot change it here.");
  });

  it("admin unreadable and shared fallback are read-only with no edit controls; direct writes are refused", async () => {
    await openConfig("providers-codex-policy-unknown", false);
    expect(await screen.findByText(/Codex admin requirements exist but could not be read/)).toBeVisible();
    expect(screen.queryByRole("radio", { name: /Edit supported profile/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Preview changes" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Apply changes" })).toBeNull();
    expect(document.querySelector(".pw-config")!.querySelectorAll("input:not([disabled]), select:not([disabled]), textarea:not([disabled])")).toHaveLength(0);
    expect(mutations()).toEqual([]);
    const unknownRefusal = mock.handle("PUT", "/api/engines/codex/config", { edits: [{ key: "approval_policy", value: "never" }], expected_generation: "sha256:codex-7f3a" });
    expect(unknownRefusal.status).toBe(409);
    expect(JSON.stringify(unknownRefusal.body)).toContain("Codex admin requirements exist but could not be read, so Orbyn cannot tell whether they lock these values. Edits are refused until they can be read. Nothing was changed.");
    // A second render is not needed: open the fallback scenario in a separate test below.
  });

  it("shared fallback is read-only with the exact reason and no editable controls; direct write is refused", async () => {
    await openConfig("providers-codex-policy-fallback", false);
    expect(await screen.findByText(/This connection's own Codex home could not be isolated/)).toBeVisible();
    expect(screen.queryByRole("radio", { name: /Edit supported profile/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Preview changes" })).toBeNull();
    expect(document.querySelector(".pw-config")!.querySelectorAll("input:not([disabled]), select:not([disabled]), textarea:not([disabled])")).toHaveLength(0);
    expect(mutations()).toEqual([]);
    const refusal = mock.handle("PUT", "/api/engines/codex/config", { edits: [{ key: "approval_policy", value: "never" }], expected_generation: "sha256:codex-7f3a" });
    expect(refusal.status).toBe(409);
    expect(JSON.stringify(refusal.body)).toContain("This connection's own Codex home could not be isolated; this is the shared Codex config, so Orbyn will not edit it here to avoid changing other Codex connections. Nothing was changed.");
  });

  it("structured approval_policy is non-editable while sandbox stays editable; edit refusal is 409 config_structured_value; reset preserves the structured value", async () => {
    const user = await openConfig("providers-codex-policy-structured");
    const approval = await screen.findByRole("combobox", { name: "Approval policy value" });
    expect(approval).toBeDisabled();
    expect(approval).toHaveValue("Structured value");
    const approvalField = approval.closest("[data-config-key=\"approval_policy\"]") as HTMLElement;
    expect(approvalField).toHaveAttribute("data-editable", "false");
    expect(approvalField).toHaveAttribute("data-locked-by", "Codex config.toml");
    expect(approvalField).toHaveAttribute("data-locked-value", "Structured value");
    expect(screen.getByText(/Locked by Codex config.toml/)).toBeVisible();
    const sandbox = screen.getByRole("combobox", { name: "Sandbox mode value" });
    expect(sandbox).toBeEnabled();
    expect(sandbox).toHaveValue("workspace-write");
    const refusal = mock.handle("PUT", "/api/engines/codex/config", { edits: [{ key: "approval_policy", value: "never" }], expected_generation: "sha256:codex-7f3a" });
    expect(refusal.status).toBe(409);
    expect(JSON.stringify(refusal.body)).toContain("The Codex profile sets `approval_policy` to a structured value Orbyn cannot edit. Edit it in the provider's own configuration.");
    await user.selectOptions(sandbox, "read-only");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const preview = await screen.findByRole("table", { name: "Preview changes" });
    expect(within(preview).queryByText("Approval policy", { selector: "b" })).toBeNull();
    expect(within(preview).getByText("Sandbox mode", { selector: "b" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    expect(await screen.findByText("Written · 1 change")).toBeVisible();
    expect(configPuts()[0]?.body).toEqual({ edits: [{ key: "sandbox_mode", value: "read-only" }], expected_generation: "sha256:codex-7f3a" });
    // Reset removes the other managed keys but preserves the structured permission value.
    await user.click(screen.getByRole("button", { name: "Reset to Orbyn defaults" }));
    const confirm = await screen.findByRole("dialog", { name: "Reset managed keys to Orbyn defaults?" });
    await user.click(within(confirm).getByRole("button", { name: "Reset managed keys" }));
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Approval policy value" })).toHaveValue("Structured value"));
    expect(screen.getByRole("combobox", { name: "Approval policy value" })).toBeDisabled();
    expect(screen.getByRole("combobox", { name: "Sandbox mode value" })).toHaveValue("");
  });
});
