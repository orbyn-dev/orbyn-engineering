import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { engineTools } from "../../../../mock/fixtures";
import { api } from "../../../api/client";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { ToolsConnectorsSection } from "./ToolsConnectors";

/** Settings > Tools and connectors as the Engineer designs draw it (frames s-tools-claude, s-tools-codex, s-tools-error). */
beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
  useWorkspace.setState({
    engines: { data: [
      { id: "claude", name: "Claude Code", installed: true, capabilities: { managed: true } },
      { id: "codex", name: "Codex", installed: true, capabilities: { managed: true } },
    ] as never, error: null, loading: false },
  });
});
afterEach(() => vi.restoreAllMocks());

it("s-tools-claude: Claude Code's tab lists the groups it reported, read-only, with each entry's state", async () => {
  // The design reads the list when each run starts, so the source is the run's.
  vi.spyOn(api, "engineTools").mockImplementation(async (engine) => ({ ...engineTools(engine), source: "run" }));
  render(<ToolsConnectorsSection />);
  const tabs = screen.getByRole("tablist", { name: "Engine" });
  expect(within(tabs).getByRole("tab", { name: "Claude Code" })).toHaveAttribute("aria-selected", "true");
  expect(within(tabs).getByRole("tab", { name: "Codex" })).toBeVisible();
  expect(await screen.findByText(/^Last checked \d{2}:\d{2}$/)).toBeVisible();
  expect(screen.getByRole("button", { name: "Check again" })).toBeVisible();
  expect(screen.getByText("Read from Claude Code when each run starts; projects can differ. Orbyn shows what the engine reports and changes nothing: to turn a tool on or off, use the engine’s own settings.")).toBeVisible();

  const group = (name: string) => screen.getByRole("region", { name });
  expect(within(group("Built-in")).getByText("3")).toBeVisible();
  expect(within(group("Orbyn")).getByText("5")).toBeVisible();
  const mcp = group("Your MCP servers");
  expect(within(mcp).getByText("2")).toBeVisible();
  expect(within(mcp).getByText("github")).toBeVisible();
  expect(within(mcp).getByText("postgres-dev")).toBeVisible();
  expect(within(mcp).getByText("Failed")).toBeVisible();
  expect(within(mcp).getByText("Ready")).toBeVisible();
  const connectors = group("Connectors");
  expect(within(connectors).getByText("Vercel")).toBeVisible();
  expect(within(connectors).getByText("Google Drive")).toBeVisible();
  expect(within(connectors).getByText("Needs sign-in")).toBeVisible();
  expect(within(connectors).getByRole("link", { name: /Sign in/ })).toBeVisible();
  expect(within(group("Plugins")).getByText("1")).toBeVisible();
  expect(within(group("Skills")).getByText("39")).toBeVisible();
  expect(within(group("Skills")).getByRole("link", { name: "Open Skills" })).toBeVisible();
  // Read-only: no switch anywhere. The design draws a Fix button on the failed server; the app's button is Details.
  expect(screen.queryByRole("switch")).toBeNull();
});

it("s-tools-codex: Codex's tab says it is read when the page opens and that Codex reports no built-in tools", async () => {
  vi.spyOn(api, "engineTools").mockImplementation(async (engine) => engineTools(engine));
  const user = userEvent.setup();
  render(<ToolsConnectorsSection />);
  await user.click(screen.getByRole("tab", { name: "Codex" }));
  expect(await screen.findByText("Read from Codex when this page opens. Orbyn shows what Codex reports and changes nothing: to turn a tool on or off, use Codex’s own settings.")).toBeVisible();
  const mcp = screen.getByRole("region", { name: "Your MCP servers" });
  expect(within(mcp).getByText("filesystem")).toBeVisible();
  const connectors = screen.getByRole("region", { name: "Connectors" });
  for (const name of ["GitHub", "Gmail", "Google Calendar"]) expect(within(connectors).getByText(name)).toBeVisible();
  expect(within(connectors).getByText("Needs sign-in")).toBeVisible();
  expect(within(connectors).getByText("Starting…")).toBeVisible();
  expect(within(screen.getByRole("region", { name: "Plugins" })).getByText("orbyn-skills")).toBeVisible();
  expect(within(screen.getByRole("region", { name: "Skills" })).getByText("39")).toBeVisible();
  expect(screen.getByText("Codex doesn’t report its built-in tools.")).toBeVisible();
});

it("s-tools-error: a check that fails keeps the last list, dims it, and offers Retry under Couldn’t check Codex tools", async () => {
  const user = userEvent.setup();
  const read = vi.spyOn(api, "engineTools").mockImplementation(async (engine) => engineTools(engine));
  render(<ToolsConnectorsSection />);
  await user.click(screen.getByRole("tab", { name: "Codex" }));
  await screen.findByRole("region", { name: "Connectors" });
  read.mockRejectedValue(new Error("down"));
  await user.click(screen.getByRole("button", { name: "Check again" }));
  const alert = await screen.findByRole("alert");
  expect(within(alert).getByText("Couldn’t check Codex tools")).toBeVisible();
  expect(within(alert).getByText(/Codex didn’t answer\. The list below is from \d{2}:\d{2}\./)).toBeVisible();
  expect(within(alert).getByRole("button", { name: "Retry" })).toBeVisible();
  expect(screen.getByText(/^Last checked \d{2}:\d{2}$/)).toBeVisible();
  const list = screen.getByRole("region", { name: "Connectors" }).closest(".tg-stale");
  expect(list).not.toBeNull();
  await waitFor(() => expect(screen.getByRole("region", { name: "Your MCP servers" })).toBeVisible());
});
