import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { wireWrites } from "../../../../../wire.test-support";
import { ProvidersSection } from "../../Providers";

/** Round-25 Permissions & MCP: read-only, honest reported/empty/absent/locked/unknown, no writes, Config pointer only when truthful. */
let mock: MockApi;
const writes = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query"));
const PROJECTS = [{ id: "p-app", name: "Orbyn App" }, { id: "p-two", name: "Second" }];
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ offline: false });
});
afterEach(() => {
  useConnection.setState({ offline: false });
});

async function openBehavior(scenario: string, provider: string, projects: Array<{ id: string; name: string }> = PROJECTS) {
  mock.reset(scenario as never);
  useWorkspace.setState({ projects: { data: projects as never, error: null, loading: false } });
  await useWorkspace.getState().refreshEngines();
  const user = userEvent.setup();
  render(<ProvidersSection />);
  await screen.findByRole("table", { name: "Providers" });
  await user.click(await screen.findByRole("button", { name: provider }));
  await user.click(await screen.findByRole("tab", { name: "Behavior" }));
  await screen.findByRole("tabpanel");
  return user;
}
const policyRegion = () => screen.findByRole("region", { name: "Permissions & MCP" });
const rowOf = (region: HTMLElement, name: string) => region.querySelector(`[data-policy-row="${name}"]`) as HTMLElement | null;
const onlyControlIsOpenConfig = (region: HTMLElement) => {
  expect(region.querySelectorAll("input, select, textarea, [contenteditable]")).toHaveLength(0);
  const buttons = within(region).queryAllByRole("button");
  expect(buttons.map((button) => button.textContent)).toEqual(["Open Config"]);
};
const noConfigPointer = (region: HTMLElement) => {
  expect(within(region).queryByRole("button", { name: "Open Config" })).toBeNull();
  expect(region.querySelectorAll("input, select, textarea, [contenteditable], button")).toHaveLength(0);
};

describe("Permissions & MCP (Round-25)", () => {
  it("Codex: shows reported MCP names/count/transport and approval/sandbox read-only, with an Open Config pointer that only navigates", async () => {
    const user = await openBehavior("providers-mcp-permissions", "Codex");
    const region = await policyRegion();
    expect(within(region).getByRole("heading", { name: "Permissions & MCP" })).toBeVisible();
    expect(within(region).getByText("Read-only")).toBeVisible();
    expect(within(region).getByText("Not editable here")).toBeVisible();
    expect(region).toHaveAttribute("data-policy-section", "mcp-permissions");
    expect(region).toHaveAttribute("data-owner", "user");
    expect(region).toHaveAttribute("data-read-only", "true");
    expect(region).toHaveAttribute("data-locks-unknown", "false");
    expect(region).toHaveAttribute("data-config-pointer", "true");
    const mcp = rowOf(region, "mcp")!;
    expect(mcp).toHaveAttribute("data-mcp-count", "3");
    expect(mcp).toHaveAttribute("data-mcp-scope", "config");
    expect(mcp).toHaveAttribute("data-mcp-omitted", "0");
    expect(within(mcp).getByText("3 servers")).toBeVisible();
    expect(within(mcp).getByText("Config file")).toBeVisible();
    expect(within(mcp).getByText("Codex config.toml")).toBeVisible();
    const list = within(mcp).getByRole("list", { name: "MCP servers reported by the provider" });
    const items = within(list).getAllByRole("listitem");
    expect(items).toHaveLength(3);
    expect(items.map((item) => item.getAttribute("data-mcp-server"))).toEqual(["filesystem", "linear", "notion"]);
    expect(items.map((item) => item.getAttribute("data-transport"))).toEqual(["stdio", "sse", "http"]);
    const permissions = rowOf(region, "permissions")!;
    expect(permissions).toHaveAttribute("data-permissions-configured", "true");
    expect(within(permissions).getByText("on-request")).toBeVisible();
    expect(within(permissions).getByText("workspace-write")).toBeVisible();
    expect(within(permissions).getByText("Codex config.toml")).toBeVisible();
    expect(within(region).getByText("You (user-owned profile)")).toBeVisible();
    const text = region.textContent ?? "";
    expect(text).not.toMatch(/\/Users|\/home|Bearer\s|sk-|password|secret|https?:\/\/|token/i);
    onlyControlIsOpenConfig(region);
    expect(within(region).getByText("Config edits model, effort, Codex approval and sandbox permissions, and MCP servers; saved commands, arguments and URLs are never shown.")).toBeVisible();
    expect(writes()).toHaveLength(0);
    await user.click(within(region).getByRole("button", { name: "Open Config" }));
    await waitFor(() => expect(screen.getByRole("tab", { name: "Config" })).toHaveAttribute("aria-selected", "true"));
    expect(writes()).toHaveLength(0);
  });

  it("Claude: project .mcp.json servers and permission counts only, with the Config pointer note", async () => {
    await openBehavior("providers-mcp-permissions", "Claude Code");
    const region = await policyRegion();
    await waitFor(() => expect(rowOf(region, "mcp")).toHaveAttribute("data-mcp-scope", "project"));
    const mcp = rowOf(region, "mcp")!;
    expect(mcp).toHaveAttribute("data-mcp-count", "2");
    expect(mcp).toHaveAttribute("data-mcp-omitted", "0");
    expect(within(mcp).getByText("2 servers")).toBeVisible();
    expect(within(mcp).getAllByText("Project .mcp.json").length).toBeGreaterThanOrEqual(2);
    expect(within(mcp).getByText("atlas-docs")).toBeVisible();
    expect(within(mcp).getByText("http")).toBeVisible();
    expect(within(mcp).getByText("design-files")).toBeVisible();
    expect(within(mcp).getByText("stdio")).toBeVisible();
    const permissions = rowOf(region, "permissions")!;
    expect(within(permissions).getByText("Claude settings.json")).toBeVisible();
    expect(within(permissions).getByText("acceptEdits")).toBeVisible();
    expect(within(permissions).getByText("4 rules")).toBeVisible();
    expect(within(permissions).getByText("1 rule")).toBeVisible();
    expect(within(permissions).getByText("2 rules")).toBeVisible();
    expect(within(permissions).getByText("1 directory")).toBeVisible();
    expect(within(region).getByText("Not editable here")).toBeVisible();
    // Rule text and commands are never sent or rendered; only counts and default mode are reported.
    expect(region.textContent).not.toMatch(/Bash\(|allow\s*:|deny\s*:|\/Users|sk-|Bearer\s/i);
    onlyControlIsOpenConfig(region);
    expect(within(region).getByText("Config edits model and effort only; MCP and permission settings are preserved there, not edited.")).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("admin/MDM readable policy: shows the exact read-only reason, no values and no Config pointer", async () => {
    await openBehavior("providers-mcp-permissions-locked", "Codex");
    const region = await policyRegion();
    expect(region).toHaveAttribute("data-owner", "admin");
    expect(region).toHaveAttribute("data-locks-unknown", "false");
    expect(region).toHaveAttribute("data-config-pointer", "false");
    expect(within(region).getByText("Managed by your organization (admin/MDM policy). MCP and permission settings are read-only here and their effective values are not shown.")).toBeVisible();
    expect(within(region).getByText("Codex admin requirements")).toBeVisible();
    expect(rowOf(region, "mcp")).toBeNull();
    expect(rowOf(region, "permissions")).toBeNull();
    expect(region.textContent).not.toMatch(/notion|filesystem|on-request|workspace-write|3 servers|0 servers|Not configured/);
    noConfigPointer(region);
    expect(writes()).toHaveLength(0);
  });

  it("unknown owner: admin policy unreadable (locks_unknown) and user config unreadable both show reasons and no values", async () => {
    await openBehavior("providers-mcp-permissions-unknown", "Codex");
    const codex = await policyRegion();
    expect(codex).toHaveAttribute("data-owner", "unknown");
    expect(codex).toHaveAttribute("data-locks-unknown", "true");
    expect(codex).toHaveAttribute("data-config-pointer", "false");
    expect(within(codex).getByText("Admin policy settings exist but could not be read, so MCP and permission settings cannot be reported.")).toBeVisible();
    expect(within(codex).getByText("Codex admin requirements")).toBeVisible();
    expect(rowOf(codex, "mcp")).toBeNull();
    expect(rowOf(codex, "permissions")).toBeNull();
    noConfigPointer(codex);
    expect(writes()).toHaveLength(0);
  });

  it("unknown owner: unreadable Claude settings are not reported, with no admin claim", async () => {
    await openBehavior("providers-mcp-permissions-unknown", "Claude Code");
    const region = await policyRegion();
    expect(region).toHaveAttribute("data-owner", "unknown");
    expect(region).toHaveAttribute("data-locks-unknown", "false");
    expect(region).toHaveAttribute("data-config-pointer", "false");
    expect(within(region).getByText("The Claude settings could not be read safely; MCP and permission settings are not reported.")).toBeVisible();
    expect(within(region).getByText("Claude settings.json")).toBeVisible();
    expect(rowOf(region, "mcp")).toBeNull();
    expect(rowOf(region, "permissions")).toBeNull();
    expect(within(region).queryByText("Claude managed policy settings")).toBeNull();
    noConfigPointer(region);
    expect(writes()).toHaveLength(0);
  });

  it("other provider (Pi): absent policy shows the exact not-reported copy and no controls", async () => {
    await openBehavior("providers-mcp-permissions-absent", "Pi");
    const region = await policyRegion();
    expect(region).toHaveAttribute("data-owner", "absent");
    expect(region).toHaveAttribute("data-read-only", "true");
    expect(region).toHaveAttribute("data-config-pointer", "false");
    expect(within(region).getByText("Not reported here. Edit MCP and permission settings in the provider's own configuration.")).toBeVisible();
    expect(within(region).getByText("Read-only")).toBeVisible();
    expect(within(region).getByText("Not editable here")).toBeVisible();
    expect(region.querySelectorAll("input, select, textarea, [contenteditable], button")).toHaveLength(0);
    expect(region.textContent).not.toMatch(/0 servers|Not configured|Supported|Not supported|false|1,048,576/);
    expect(writes()).toHaveLength(0);
  });

  it("readable empty Codex config: Not configured, 0 servers and a Config pointer", async () => {
    await openBehavior("providers-mcp-permissions-empty", "Codex");
    const region = await policyRegion();
    const permissions = rowOf(region, "permissions")!;
    expect(permissions).toHaveAttribute("data-permissions-configured", "false");
    expect(within(permissions).getAllByText("Not configured").length).toBeGreaterThanOrEqual(2);
    const mcp = rowOf(region, "mcp")!;
    expect(mcp).toHaveAttribute("data-mcp-count", "0");
    expect(within(mcp).getByText("0 servers")).toBeVisible();
    expect(within(mcp).queryByRole("list")).toBeNull();
    expect(within(region).getByText("No MCP servers or approval/sandbox settings are set in Codex config.toml.")).toBeVisible();
    expect(within(region).queryByText("Not reported")).toBeNull();
    onlyControlIsOpenConfig(region);
    expect(writes()).toHaveLength(0);
  });

  it("readable empty Claude settings + empty .mcp.json: Not configured and 0 servers, with counts zero only when reported", async () => {
    await openBehavior("providers-mcp-permissions-empty", "Claude Code");
    const region = await policyRegion();
    await waitFor(() => expect(rowOf(region, "mcp")).toHaveAttribute("data-mcp-count", "0"));
    const permissions = rowOf(region, "permissions")!;
    expect(permissions).toHaveAttribute("data-permissions-configured", "false");
    expect(within(permissions).getAllByText("Not configured", { selector: "b" }).length).toBeGreaterThanOrEqual(2);
    const mcp = rowOf(region, "mcp")!;
    expect(mcp).toHaveAttribute("data-mcp-scope", "project");
    expect(within(mcp).getByText("0 servers")).toBeVisible();
    expect(within(region).getByText("No permission rules are set in Claude settings.json.")).toBeVisible();
    expect(within(region).getByText("Project .mcp.json has no MCP servers.")).toBeVisible();
    expect(within(region).queryByText("Not reported")).toBeNull();
    onlyControlIsOpenConfig(region);
    expect(writes()).toHaveLength(0);
  });

  it("more than 50 servers: first 50 listed, omitted count shown and count arithmetic holds", async () => {
    await openBehavior("providers-mcp-permissions-omitted", "Codex");
    const region = await policyRegion();
    const mcp = rowOf(region, "mcp")!;
    expect(mcp).toHaveAttribute("data-mcp-count", "53");
    expect(mcp).toHaveAttribute("data-mcp-omitted", "3");
    expect(mcp.querySelectorAll("[data-mcp-server]")).toHaveLength(50);
    expect(within(mcp).getByText("53 servers")).toBeVisible();
    expect(within(mcp).getByText("First 50 shown · +3 not shown (53 servers total).")).toBeVisible();
    expect(within(region).getByText("Only the first 50 MCP servers are shown; the rest are counted but not listed.")).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("missing Codex config and missing Claude settings are reported as Not reported with notes, not as 0", async () => {
    await openBehavior("providers-mcp-permissions-missing", "Codex");
    const codex = await policyRegion();
    expect(codex).toHaveAttribute("data-owner", "user");
    expect(codex).toHaveAttribute("data-config-pointer", "false");
    expect(within(codex).getByText("No Codex config.toml was found; MCP and permission settings are not reported.")).toBeVisible();
    expect(rowOf(codex, "mcp")).toHaveAttribute("data-mcp-absent", "true");
    expect(rowOf(codex, "permissions")).toHaveAttribute("data-permissions-absent", "true");
    expect(codex.textContent).not.toMatch(/0 servers|Not configured|Not editable in Config/);
    noConfigPointer(codex);
    expect(writes()).toHaveLength(0);
  });

  it("missing Claude settings: permission settings Not reported, project .mcp.json still readable and no Config pointer", async () => {
    await openBehavior("providers-mcp-permissions-missing", "Claude Code");
    const region = await policyRegion();
    expect(region).toHaveAttribute("data-config-pointer", "false");
    expect(within(region).getByText("No Claude settings.json was found; permission settings are not reported.")).toBeVisible();
    await waitFor(() => expect(rowOf(region, "mcp")).toHaveAttribute("data-mcp-count", "2"));
    expect(rowOf(region, "permissions")).toHaveAttribute("data-permissions-absent", "true");
    expect(within(region).getByText("Project .mcp.json is read independently of Claude settings.json.")).toBeVisible();
    noConfigPointer(region);
    expect(writes()).toHaveLength(0);
  });

  it("Claude with no project: MCP is Not reported with a note while Claude settings permissions still show", async () => {
    await openBehavior("providers-mcp-permissions-claude-no-project", "Claude Code", []);
    const region = await policyRegion();
    expect(region).toHaveAttribute("data-owner", "user");
    expect(region).toHaveAttribute("data-config-pointer", "true");
    const permissions = rowOf(region, "permissions")!;
    expect(within(permissions).getByText("default")).toBeVisible();
    expect(within(permissions).getByText("3 rules")).toBeVisible();
    expect(within(permissions).getByText("0 rules")).toBeVisible();
    expect(within(permissions).getByText("0 directories")).toBeVisible();
    expect(rowOf(region, "mcp")).toHaveAttribute("data-mcp-absent", "true");
    expect(within(region).getByText("Not reported", { selector: "p" })).toBeVisible();
    expect(within(region).getByText("No project is selected, so project .mcp.json cannot be read; MCP servers are not reported.")).toBeVisible();
    onlyControlIsOpenConfig(region);
    expect(writes()).toHaveLength(0);
  });

  it("existing Behavior content remains and other providers show only the absent subsection", async () => {
    const user = await openBehavior("providers", "DeepSeek Harness");
    const region = await policyRegion();
    expect(region).toHaveAttribute("data-owner", "absent");
    await user.click(screen.getByText("Resolution details", { selector: "summary" }));
    expect(screen.getByRole("table", { name: "Requested, sent and confirmed values" })).toBeVisible();
    expect(screen.getByRole("table", { name: "Selection layers" })).toBeVisible();
    expect(writes()).toHaveLength(0);
  });
});
