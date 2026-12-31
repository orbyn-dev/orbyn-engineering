import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { holdFetch, wireWrites } from "../../../../../wire.test-support";
import { withoutAcknowledgedDrafts, withoutAcknowledgedMcpEdits } from "../areas/mcp/useConfigPreview";
import { ProvidersSection } from "../../Providers";

/** Round-28: Codex MCP server editing in Config — names/transports only; command/args/url are write-only and never echoed. */
let mock: MockApi;
beforeEach(() => { mock = installMockFetch(); useConnection.setState({ offline: false }); });
afterEach(() => { useConnection.setState({ offline: false }); });
const mutations = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query") && !call.path.endsWith("/config/preview"));
const previews = () => wireWrites().filter((call) => call.method === "POST" && call.path === "/api/engines/codex/config/preview");
const puts = () => wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/engines/codex/config");
const resets = () => wireWrites().filter((call) => call.method === "POST" && call.path === "/api/engines/codex/config/reset");
const restores = () => wireWrites().filter((call) => call.method === "POST" && call.path === "/api/engines/codex/config/restore");

async function openMcp(scenario: string, edit = true) {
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
  await screen.findByRole("heading", { name: /^MCP servers/ });
  return user;
}
const mcpSection = () => document.querySelector("[data-config-mcp]") as HTMLElement;
const rows = () => [...mcpSection().querySelectorAll("[data-config-mcp-server]")].map((row) => `${row.getAttribute("data-config-mcp-server")}:${row.getAttribute("data-mcp-transport")}`);
async function fillAdd(user: ReturnType<typeof userEvent.setup>, fields: { name: string; transport?: string; command?: string; args?: string; url?: string }) {
  await user.click(screen.getByRole("button", { name: "Add MCP server" }));
  const form = await screen.findByRole("group", { name: "Add MCP server" });
  await user.type(within(form).getByLabelText("MCP server name"), fields.name);
  if (fields.transport) await user.selectOptions(within(form).getByLabelText("Transport"), fields.transport);
  if (fields.command !== undefined) await user.type(within(form).getByLabelText("Command"), fields.command);
  if (fields.args !== undefined) await user.type(within(form).getByLabelText("Arguments (one per line)"), fields.args);
  if (fields.url !== undefined) await user.type(within(form).getByLabelText("URL"), fields.url);
  await user.click(within(form).getByRole("button", { name: "Save server" }));
  return form;
}
async function editRow(user: ReturnType<typeof userEvent.setup>, name: string) {
  await user.click(screen.getByRole("button", { name: `Edit ${name}` }));
  return screen.findByRole("group", { name: `Edit MCP server ${name}` });
}
async function previewAndApply(user: ReturnType<typeof userEvent.setup>, tableName = "MCP server changes") {
  await user.click(screen.getByRole("button", { name: "Preview changes" }));
  const table = await screen.findByRole("table", { name: tableName });
  await user.click(screen.getByRole("button", { name: "Apply changes" }));
  return table;
}

describe("Codex MCP server editing in Config (Round-28)", () => {
  it("lists names and transports only and offers add/edit/remove in edit mode", async () => {
    await openMcp("providers-codex-mcp");
    const section = mcpSection();
    expect(section).toHaveAttribute("data-mcp-editable", "true");
    expect(section).toHaveAttribute("data-mcp-count", "3");
    expect(rows()).toEqual(["filesystem:stdio", "linear:stdio", "notion:http"]);
    expect(within(section).getByRole("button", { name: "Add MCP server" })).toBeEnabled();
    expect(within(section).getByRole("button", { name: "Edit notion" })).toBeEnabled();
    expect(within(section).getByRole("button", { name: "Remove linear" })).toBeEnabled();
    expect(section.textContent).not.toMatch(/node\b|https?:\/\/|--safe|\/srv\//);
    expect(mutations()).toEqual([]);
  });

  it("adds a stdio server with write-only command/args: preview shows name/transport/action only, apply sends them once and readback never echoes them", async () => {
    const user = await openMcp("providers-codex-mcp");
    const cmd = "sentinel-command-abc";
    const arg = "sentinel-arg-def";
    await fillAdd(user, { name: "docs", command: cmd, args: `${arg}\n--flag` });
    const pending = screen.getByText("Pending MCP changes");
    expect(pending).toBeVisible();
    expect(screen.getByText("Add docs (stdio)")).toBeVisible();
    expect(document.body.textContent).not.toContain(cmd);
    expect(document.body.textContent).not.toContain(arg);
    expect(mutations()).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const table = await screen.findByRole("table", { name: "MCP server changes" });
    expect(within(table).getByText("docs", { selector: "b" })).toBeVisible();
    expect(within(table).getByText("stdio")).toBeVisible();
    expect(within(table).getByText("Add")).toBeVisible();
    expect(table.textContent).not.toContain(cmd);
    expect(table.textContent).not.toContain(arg);
    expect(document.body.textContent).not.toContain(cmd);
    expect(document.body.textContent).not.toContain(arg);
    expect(mutations()).toEqual([]);
    expect(previews()).toHaveLength(1);
    const previewBody = previews()[0]?.body as { edits: unknown[]; mcp_edits: Array<Record<string, unknown>> };
    expect(previewBody.edits).toEqual([]);
    expect(previewBody.mcp_edits).toEqual([{ action: "add", name: "docs", transport: "stdio", command: cmd, args: [arg, "--flag"] }]);
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    expect(await screen.findByText("Written · 1 change")).toBeVisible();
    expect(puts()).toHaveLength(1);
    expect(puts()[0]?.body).toEqual({ edits: [], mcp_edits: [{ action: "add", name: "docs", transport: "stdio", command: cmd, args: [arg, "--flag"] }], expected_generation: "sha256:codex-7f3a" });
    expect(rows()).toEqual(["docs:stdio", "filesystem:stdio", "linear:stdio", "notion:http"]);
    expect(document.body.textContent).not.toContain(cmd);
    expect(document.body.textContent).not.toContain(arg);
    // Re-opening edit shows blank write-only fields, never the stored command/args.
    await editRow(user, "docs");
    expect(screen.getByLabelText("Command")).toHaveValue("");
    expect(screen.getByLabelText("Arguments (one per line)")).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: "Edit docs" })).toHaveFocus();
  });

  it("drops the preview when leaving Config discards write-only inputs", async () => {
    const user = await openMcp("providers-codex-mcp");
    await fillAdd(user, { name: "docs", command: "docs-cli" });
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("button", { name: "Apply changes" });
    await user.click(screen.getByRole("tab", { name: "Models" }));
    await user.click(await screen.findByRole("tab", { name: "Advanced" }));
    await screen.findByRole("heading", { name: /^MCP servers/ });
    expect(screen.queryByRole("button", { name: "Apply changes" })).toBeNull();
    expect(puts()).toHaveLength(0);
  });

  it("rename-only update preserves the saved connection: payload has no command/args/url and preview says Preserved", async () => {
    const user = await openMcp("providers-codex-mcp");
    const form = await editRow(user, "notion");
    expect(within(form).getByLabelText("URL")).toHaveValue("");
    await user.type(within(form).getByLabelText("New name (optional)"), "notion-web");
    await user.click(within(form).getByRole("button", { name: "Save server" }));
    expect(mutations()).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const table = await screen.findByRole("table", { name: "MCP server changes" });
    expect(within(table).getByText("notion → notion-web", { selector: "b" })).toBeVisible();
    expect(within(table).getByText("Preserved")).toBeVisible();
    expect(JSON.stringify(previews()[0]?.body)).not.toContain("command");
    expect(JSON.stringify(previews()[0]?.body)).not.toContain("url");
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    await screen.findByText("Written · 1 change");
    expect(JSON.stringify(puts()[0]?.body)).toContain('"action":"update"');
    expect(JSON.stringify(puts()[0]?.body)).not.toContain("command");
    expect(JSON.stringify(puts()[0]?.body)).not.toContain("args");
    expect(JSON.stringify(puts()[0]?.body)).not.toContain("url");
    expect(rows()).toContain("notion-web:http");
    expect(rows()).not.toContain("notion:http");
  });

  it("transport change requires the new connection value (http → stdio needs a command; stdio → http needs a URL) and replaces old fields", async () => {
    const user = await openMcp("providers-codex-mcp");
    let form = await editRow(user, "notion");
    await user.selectOptions(within(form).getByLabelText("Transport"), "stdio");
    expect(within(form).queryByLabelText("URL")).toBeNull();
    await user.click(within(form).getByRole("button", { name: "Save server" }));
    expect(document.querySelector("[data-mcp-error]")).toHaveTextContent("The stdio MCP server `notion` needs a command.");
    expect(screen.getByRole("button", { name: "Preview changes" })).toBeDisabled();
    expect(mutations()).toEqual([]);
    await user.type(within(form).getByLabelText("Command"), "sentinel-node");
    await user.click(within(form).getByRole("button", { name: "Save server" }));
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const table = await screen.findByRole("table", { name: "MCP server changes" });
    expect(within(table).getByText("http → stdio")).toBeVisible();
    expect(within(table).getByText("Replaced (not shown)")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    await screen.findByText("Written · 1 change");
    expect(puts()[0]?.body).toMatchObject({ mcp_edits: [{ action: "update", name: "notion", transport: "stdio", command: "sentinel-node" }] });
    expect(JSON.stringify(puts()[0]?.body)).not.toContain("url");
    expect(rows()).toContain("notion:stdio");
    // stdio → http requires URL, then replaces command/args.
    form = await editRow(user, "filesystem");
    await user.selectOptions(within(form).getByLabelText("Transport"), "http");
    await user.click(within(form).getByRole("button", { name: "Save server" }));
    expect(document.querySelector("[data-mcp-error]")).toHaveTextContent("The http MCP server `filesystem` needs a URL.");
    await user.type(within(form).getByLabelText("URL"), "https://sentinel-url.example/mcp");
    await user.click(within(form).getByRole("button", { name: "Save server" }));
    await previewAndApply(user);
    expect(puts()[1]?.body).toMatchObject({ mcp_edits: [{ action: "update", name: "filesystem", transport: "http", url: "https://sentinel-url.example/mcp" }] });
    expect(JSON.stringify(puts()[1]?.body)).not.toContain("command");
    expect(rows()).toContain("filesystem:http");
  });

  it("removes only the target server and shows a Remove row with no write-only values", async () => {
    const user = await openMcp("providers-codex-mcp");
    await user.click(screen.getByRole("button", { name: "Remove linear" }));
    expect(document.querySelector("[data-mcp-pending]")).toHaveTextContent("Remove linear");
    expect(mutations()).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const table = await screen.findByRole("table", { name: "MCP server changes" });
    const row = within(table).getByText("linear", { selector: "b" }).closest("tr") as HTMLElement;
    expect(row).toHaveTextContent("Remove");
    expect(row).toHaveTextContent("—");
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    await screen.findByText("Written · 1 change");
    expect(puts()[0]?.body).toEqual({ edits: [], mcp_edits: [{ action: "remove", name: "linear" }], expected_generation: "sha256:codex-7f3a" });
    expect(rows()).toEqual(["filesystem:stdio", "notion:http"]);
  });

  it("validates duplicate names and URLs client-side (inline alert, Preview blocked) and surfaces the server 400 exact message", async () => {
    const user = await openMcp("providers-codex-mcp");
    const form = await fillAdd(user, { name: "notion", transport: "stdio", command: "cmd" });
    await waitFor(() => expect(document.querySelector("[data-mcp-error]")).toHaveTextContent("MCP server `notion` already exists."));
    expect(screen.getByRole("button", { name: "Preview changes" })).toBeDisabled();
    await user.clear(within(form).getByLabelText("MCP server name"));
    expect(document.querySelector("[data-mcp-error]")).toBeNull();
    await user.type(within(form).getByLabelText("MCP server name"), "valid-name");
    await user.selectOptions(within(form).getByLabelText("Transport"), "http");
    await user.type(within(form).getByLabelText("URL"), "ftp://bad.example");
    await user.click(within(form).getByRole("button", { name: "Save server" }));
    await waitFor(() => expect(document.querySelector("[data-mcp-error]")).toHaveTextContent("The URL for MCP server `valid-name` must start with http:// or https:// and be at most 2048 characters."));
    await user.click(within(form).getByRole("button", { name: "Cancel" }));
  });

  it("server 400 refusal surfaces in an alert, writes nothing and leaves no preview", async () => {
    const user = await openMcp("providers-codex-mcp-validation");
    await fillAdd(user, { name: "new-server", transport: "stdio", command: "cmd" });
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const title = await screen.findByText("Couldn't preview the change");
    const region = title.closest("[data-config-error]") as HTMLElement;
    expect(region).toHaveAttribute("role", "alert");
    expect(within(region).getByText("MCP server `new-server` already exists.")).toBeVisible();
    expect(screen.queryByRole("table", { name: "MCP server changes" })).toBeNull();
    expect(mutations()).toEqual([]);
    expect(previews()).toHaveLength(1);
  });

  it("locked/structured/fallback states show names/transports only with exact reasons and no MCP controls; direct edits are refused", async () => {
    await openMcp("providers-codex-mcp-locked");
    expect(rows()).toEqual(["filesystem:stdio", "linear:stdio", "notion:http"]);
    expect(screen.getByText("Codex admin requirements lock `mcp_servers`. Orbyn cannot change it here.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Add MCP server" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Edit filesystem" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Remove filesystem" })).toBeNull();
    expect(mutations()).toEqual([]);
    const locked = mock.handle("PUT", "/api/engines/codex/config", { edits: [], mcp_edits: [{ action: "remove", name: "linear" }], expected_generation: "sha256:codex-7f3a" });
    expect(locked.status).toBe(409);
    expect(JSON.stringify(locked.body)).toContain("Codex admin requirements lock `mcp_servers`. Orbyn cannot change it here.");
  });

  it("structured MCP is non-editable with the exact note while scalar edits still work; reset preserves the structured server", async () => {
    const user = await openMcp("providers-codex-mcp-structured");
    expect(rows()).toEqual(["broken:unknown"]);
    expect(screen.getByText("The Codex profile's `mcp_servers` has a shape Orbyn cannot edit. Edit MCP servers in the provider's own configuration.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Add MCP server" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Edit broken" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Remove broken" })).toBeNull();
    const refusal = mock.handle("PUT", "/api/engines/codex/config", { edits: [], mcp_edits: [{ action: "remove", name: "broken" }], expected_generation: "sha256:codex-7f3a" });
    expect(refusal.status).toBe(409);
    expect(JSON.stringify(refusal.body)).toContain("config_mcp_structured");
    const effort = await screen.findByRole("textbox", { name: "Reasoning effort value" });
    await user.clear(effort);
    await user.type(effort, "high");
    await previewAndApply(user, "Preview changes");
    expect(await screen.findByText("Written · 1 change")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Reset to Orbyn defaults" }));
    const confirm = await screen.findByRole("dialog", { name: "Reset managed keys to Orbyn defaults?" });
    await user.click(within(confirm).getByRole("button", { name: "Reset managed keys" }));
    await waitFor(() => expect(rows()).toEqual(["broken:unknown"]));
    expect(JSON.stringify(resets().at(-1)?.body)).not.toContain("mcp_edits");
  });

  it("empty and missing configs are editable: empty list copy, missing note, add + apply (expected_generation absent creates)", async () => {
    let user = await openMcp("providers-codex-mcp-empty");
    expect(screen.getByText("No MCP servers are configured in Codex config.toml.")).toBeVisible();
    expect(rows()).toEqual([]);
    expect(screen.queryByText(/does not exist yet/)).toBeNull();
    await user.click(screen.getByRole("button", { name: "Add MCP server" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    cleanup();
    user = await openMcp("providers-codex-mcp-missing");
    await screen.findByText("The profile does not exist yet; saving a value creates it.");
    await fillAdd(user, { name: "alpha", transport: "http", url: "https://alpha.example/mcp" });
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "MCP server changes" });
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    await screen.findByText("Written · 1 change");
    expect(puts()[0]?.body).toEqual({ edits: [], mcp_edits: [{ action: "add", name: "alpha", transport: "http", url: "https://alpha.example/mcp" }], expected_generation: "absent" });
    await waitFor(() => expect(rows()).toEqual(["alpha:http"]));
    await waitFor(() => expect(screen.queryByText(/does not exist yet/)).toBeNull());
  });

  it("restores a whole-file snapshot including MCP (diff summary) and reset preserves MCP", async () => {
    const user = await openMcp("providers-codex-mcp-previous");
    expect(rows()).toEqual(["filesystem:stdio", "linear:stdio", "notion:http"]);
    await user.click(screen.getByRole("button", { name: "Restore previous version" }));
    const dialog = await screen.findByRole("dialog", { name: /^Restore the version from/ });
    await user.click(within(dialog).getByRole("button", { name: "Restore version" }));
    await waitFor(() => expect(restores()).toHaveLength(1));
    await screen.findByText(/Restored the version from/);
    expect(screen.getByText(/MCP servers changed: \+1 \/ −2 \/ transport changed 0\./)).toBeVisible();
    await waitFor(() => expect(rows()).toEqual(["filesystem:stdio", "legacy:http"]));
    await user.click(screen.getByRole("button", { name: "Reset to Orbyn defaults" }));
    const confirm = await screen.findByRole("dialog", { name: "Reset managed keys to Orbyn defaults?" });
    await user.click(within(confirm).getByRole("button", { name: "Reset managed keys" }));
    await waitFor(() => expect(resets()).toHaveLength(1));
    expect(JSON.stringify(resets()[0]?.body)).not.toContain("mcp_edits");
    expect(rows()).toEqual(["filesystem:stdio", "legacy:http"]);
  });

  it("marks MCP preview table for narrow card stacking with data-label attributes and uses non-repetitive pending copy for singular, plural, combined, and no-change previews (UX-176, UX-177)", async () => {
    const user = await openMcp("providers-codex-mcp");
    // Singular MCP change.
    await fillAdd(user, { name: "docs", command: "docs-cli" });
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const table = await screen.findByRole("table", { name: "MCP server changes" });
    expect(table).toHaveClass("pw-preview-table");
    const cells = table.querySelectorAll("tbody tr:first-child td");
    expect(Array.from(cells).map((cell) => cell.getAttribute("data-label"))).toEqual(["Transport", "Action", "Connection"]);
    expect(screen.getByText("1 MCP server change is pending. Nothing is written yet.")).toBeVisible();
    expect(document.body.textContent).not.toContain("would change");

    // Plural MCP changes.
    await fillAdd(user, { name: "search", transport: "http", url: "https://search.example/mcp" });
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    expect(await screen.findByText("2 MCP server changes are pending. Nothing is written yet.")).toBeVisible();

    // Combined managed key + MCP server changes.
    const effort = await screen.findByRole("textbox", { name: "Reasoning effort value" });
    await user.clear(effort);
    await user.type(effort, "high");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    expect(await screen.findByText("1 managed key and 2 MCP server changes are pending. Nothing is written yet.")).toBeVisible();

    const css = readFileSync(join(process.cwd(), "src/features/settings/providers/workspace/providerAreas.css"), "utf8");
    expect(css).toMatch(/\.pw-table\.pw-preview-table tbody td:last-child:nth-child\(even\)\s*\{\s*grid-column:\s*1 \/ -1;\s*\}/);
  });

  it("reserves names with pending removals against conflicting renames and adds while keeping the removal queued", async () => {
    const user = await openMcp("providers-codex-mcp");
    await user.click(screen.getByRole("button", { name: "Remove linear" }));
    const pendingItems = () => [...document.querySelectorAll("[data-mcp-pending] li")].map((li) => `${li.getAttribute("data-mcp-pending-action")}:${li.getAttribute("data-mcp-pending-name")}`);
    expect(pendingItems()).toEqual(["remove:linear"]);

    // Attempt to rename notion -> linear while Remove linear is pending.
    const editForm = await editRow(user, "notion");
    await user.type(within(editForm).getByLabelText("New name (optional)"), "linear");
    await user.click(within(editForm).getByRole("button", { name: "Save server" }));
    const renameAlert = document.querySelector("[data-mcp-error]") as HTMLElement;
    expect(renameAlert).toHaveAttribute("role", "alert");
    expect(renameAlert).toHaveTextContent("MCP server `linear` is reserved while its removal is pending.");
    expect(screen.getByRole("button", { name: "Preview changes" })).toBeDisabled();
    expect(pendingItems()).toEqual(["remove:linear"]);
    expect(document.querySelector("[data-mcp-pending]")?.textContent).not.toContain("notion → linear");
    await user.click(within(editForm).getByRole("button", { name: "Cancel" }));

    // Attempt to add a server with the reserved name (with surrounding spaces).
    const addForm = await fillAdd(user, { name: " linear ", command: "linear-cli" });
    const addAlert = document.querySelector("[data-mcp-error]") as HTMLElement;
    expect(addAlert).toHaveAttribute("role", "alert");
    expect(addAlert).toHaveTextContent("MCP server `linear` is reserved while its removal is pending.");
    expect(pendingItems()).toEqual(["remove:linear"]);
    await user.click(within(addForm).getByRole("button", { name: "Cancel" }));

    // Preview still contains only the intact removal.
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const table = await screen.findByRole("table", { name: "MCP server changes" });
    const previewRows = [...table.querySelectorAll("tbody tr")];
    expect(previewRows).toHaveLength(1);
    expect(previewRows[0]).toHaveAttribute("data-mcp-change-action", "remove");
    expect(previewRows[0]).toHaveAttribute("data-mcp-change-name", "linear");
  });

  it("preserves both a queued removal and a subsequent non-conflicting rename in order", async () => {
    const user = await openMcp("providers-codex-mcp");
    await user.click(screen.getByRole("button", { name: "Remove linear" }));
    const editForm = await editRow(user, "notion");
    await user.type(within(editForm).getByLabelText("New name (optional)"), "notion-web");
    await user.click(within(editForm).getByRole("button", { name: "Save server" }));

    const pendingRows = [...document.querySelectorAll("[data-mcp-pending] li")];
    expect(pendingRows.map((row) => [row.getAttribute("data-mcp-pending-action"), row.getAttribute("data-mcp-pending-name"), row.querySelector("b")?.textContent])).toEqual([
      ["remove", "linear", "Remove linear"],
      ["update", "notion", "Update notion → notion-web"],
    ]);

    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    const table = await screen.findByRole("table", { name: "MCP server changes" });
    const previewRows = [...table.querySelectorAll("tbody tr")];
    expect(previewRows.map((row) => [row.getAttribute("data-mcp-change-action"), row.getAttribute("data-mcp-change-name"), row.querySelector("th")?.textContent])).toEqual([
      ["remove", "linear", "linear"],
      ["update", "notion", "notion → notion-web"],
    ]);

    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    expect(await screen.findByText("Written · 2 changes")).toBeVisible();
    expect(puts()[0]?.body).toEqual({
      edits: [],
      mcp_edits: [
        { action: "remove", name: "linear" },
        { action: "update", name: "notion", rename_to: "notion-web" },
      ],
      expected_generation: "sha256:codex-7f3a",
    });
    expect(rows()).toEqual(["filesystem:stdio", "notion-web:http"]);
  });

  it("disables MCP controls during a delayed Apply, ignores concurrent mutations, and keeps unacknowledged edits intact", async () => {
    const user = await openMcp("providers-codex-mcp");
    await user.click(screen.getByRole("button", { name: "Remove linear" }));
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "MCP server changes" });

    const held = holdFetch("PUT", "/api/engines/codex/config", { times: 1 });
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    await waitFor(() => expect(puts()).toHaveLength(1));
    expect(puts()[0]?.body).toEqual({
      edits: [],
      mcp_edits: [{ action: "remove", name: "linear" }],
      expected_generation: "sha256:codex-7f3a",
    });

    // All add/edit/remove/discard controls must be disabled while Apply is in flight; Apply stays focusable with aria-disabled/aria-busy.
    for (const label of [
      "Add MCP server",
      "Edit filesystem",
      "Remove filesystem",
      "Edit linear",
      "Remove linear",
      "Edit notion",
      "Remove notion",
      "Discard Remove linear",
      "Discard preview",
    ]) {
      expect(screen.getByRole("button", { name: label })).toBeDisabled();
    }
    const applyBtn = screen.getByRole("button", { name: "Apply changes" });
    expect(applyBtn).not.toBeDisabled();
    expect(applyBtn).toHaveAttribute("aria-disabled", "true");
    expect(applyBtn).toHaveAttribute("aria-busy", "true");

    // Even if triggered programmatically while applying, mutations and duplicate applies are ignored.
    fireEvent.click(applyBtn);
    expect(puts()).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Remove notion" }));
    fireEvent.click(screen.getByRole("button", { name: "Edit notion" }));
    fireEvent.click(screen.getByRole("button", { name: "Discard Remove linear" }));
    expect([...document.querySelectorAll("[data-mcp-pending] li")]).toHaveLength(1);
    expect(screen.queryByRole("group", { name: "Edit MCP server notion" })).toBeNull();

    held.release();
    expect(await screen.findByText("Written · 1 change")).toBeVisible();
    expect(rows()).toEqual(["filesystem:stdio", "notion:http"]);
    expect(document.querySelector("[data-mcp-pending]")).toBeNull();

    // Snapshot reconciliation preserves any unacknowledged edits alongside acknowledged ones.
    const removeLinear = { action: "remove" as const, name: "linear" };
    const removeNotion = { action: "remove" as const, name: "notion" };
    expect(withoutAcknowledgedMcpEdits([removeLinear, removeNotion], [removeLinear])).toEqual([removeNotion]);
    expect(withoutAcknowledgedMcpEdits([removeLinear], [removeLinear])).toEqual([]);
    const ackedDrafts = { model: "model-a" };
    expect(withoutAcknowledgedDrafts(ackedDrafts, ackedDrafts)).toEqual({});
    expect(withoutAcknowledgedDrafts({ model: "model-a", effort: "high" }, ackedDrafts)).toEqual({ effort: "high" });
    expect(withoutAcknowledgedDrafts({ model: "model-b" }, ackedDrafts)).toEqual({ model: "model-b" });
  });

  it("reserves pending-rename source names against other servers while allowing re-editing the same server's queued rename", async () => {
    const user = await openMcp("providers-codex-mcp");
    const linearForm = await editRow(user, "linear");
    await user.type(within(linearForm).getByLabelText("New name (optional)"), "linear-old");
    await user.click(within(linearForm).getByRole("button", { name: "Save server" }));

    // Another server cannot reuse the original name while the rename is pending.
    const notionConflict = await editRow(user, "notion");
    await user.type(within(notionConflict).getByLabelText("New name (optional)"), "linear");
    await user.click(within(notionConflict).getByRole("button", { name: "Save server" }));
    expect(document.querySelector("[data-mcp-error]")).toHaveTextContent("MCP server `linear` is reserved while its rename is pending.");
    await user.click(within(notionConflict).getByRole("button", { name: "Cancel" }));

    const addConflict = await fillAdd(user, { name: "linear", command: "linear-cli" });
    expect(document.querySelector("[data-mcp-error]")).toHaveTextContent("MCP server `linear` is reserved while its rename is pending.");
    await user.click(within(addConflict).getByRole("button", { name: "Cancel" }));

    // Re-editing a server with a queued rename to the same target name + updated connection succeeds.
    const notionFirst = await editRow(user, "notion");
    await user.type(within(notionFirst).getByLabelText("New name (optional)"), "notion-v2");
    await user.click(within(notionFirst).getByRole("button", { name: "Save server" }));

    const notionSecond = await editRow(user, "notion");
    await user.type(within(notionSecond).getByLabelText("New name (optional)"), "notion-v2");
    await user.type(within(notionSecond).getByLabelText("URL"), "https://notion-v2.example/mcp");
    await user.click(within(notionSecond).getByRole("button", { name: "Save server" }));
    expect(document.querySelector("[data-mcp-error]")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "MCP server changes" });
    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    expect(await screen.findByText("Written · 2 changes")).toBeVisible();
    expect(puts()[0]?.body).toEqual({
      edits: [],
      mcp_edits: [
        { action: "update", name: "linear", rename_to: "linear-old" },
        { action: "update", name: "notion", rename_to: "notion-v2", url: "https://notion-v2.example/mcp" },
      ],
      expected_generation: "sha256:codex-7f3a",
    });
  });

  it("keeps pending MCP edits intact for retry when Apply fails", async () => {
    const user = await openMcp("providers-codex-mcp");
    await user.click(screen.getByRole("button", { name: "Remove linear" }));
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "MCP server changes" });

    const prevFetch = globalThis.fetch;
    let failNextPut = true;
    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      if (failNextPut && String(url) === "/api/engines/codex/config" && (init?.method ?? "GET") === "PUT") {
        failNextPut = false;
        return new Response(JSON.stringify({ code: "internal_error", message: "Temporary write failure" }), { status: 500 });
      }
      return prevFetch(url, init);
    }));

    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    expect(await screen.findByText("Couldn't write the profile")).toBeVisible();
    expect(document.querySelector("[data-mcp-pending]")).toHaveTextContent("Remove linear");
    expect(screen.getByRole("button", { name: "Apply changes" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Remove notion" })).toBeEnabled();

    await user.click(screen.getByRole("button", { name: "Apply changes" }));
    expect(await screen.findByText("Written · 1 change")).toBeVisible();
    expect(rows()).toEqual(["filesystem:stdio", "notion:http"]);
  });
});
