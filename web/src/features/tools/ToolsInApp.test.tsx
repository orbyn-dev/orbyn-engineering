import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../api/client";
import { engineTools } from "../../../mock/fixtures";
import "../../app/routeScreens.test-support";
import { App } from "../../app/App";
import { installMockFetch } from "../../test-support";
import { useUi } from "../../product/state/ui";

beforeEach(() => {
  installMockFetch();
  useUi.setState({
    projectFolders: true,
    panelOpen: true,
    layouts: { "t-done": { panelTab: "diff", panelTabOrder: ["diff", "browser", "activity", "tools"], panelTabsClosed: ["browser", "activity", "tools"], terminalOpen: false, panelMaximized: false, panelWidth: null, sideChat: null } },
  });
  useUi.getState().setPrefs({ welcomeDone: true });
  window.location.hash = "#/threads/t-done";
});

it("opens the Tools tab from the panel launcher, shows the thread's MCP servers, and closes like any other tab", async () => {
  const user = userEvent.setup();
  render(<App />);
  // The tab is not in the row until it is asked for.
  await screen.findByRole("button", { name: "Open a tab" });
  expect(screen.queryByRole("tab", { name: "Tools" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Open a tab" }));
  await user.click(await screen.findByRole("menuitem", { name: "Tools" }));
  const tab = await screen.findByRole("tab", { name: "Tools" });
  expect(tab).toHaveAttribute("aria-selected", "true");
  expect(await screen.findByRole("region", { name: "Your MCP servers" })).toBeInTheDocument();
  // It closes like any other tab.
  fireEvent.contextMenu(screen.getByRole("tab", { selected: true }));
  await user.click(screen.getByRole("menuitem", { name: /^Close tab/ }));
  expect(screen.queryByRole("tab", { name: "Tools" })).toBeNull();
});

it("says No tools reported for this run in the Tools tab before a reporting engine has run", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "threadTools").mockResolvedValue({ ...engineTools("claude"), reported: false, groups: [], not_reported: [] });
  render(<App />);
  await user.click(await screen.findByRole("button", { name: "Open a tab" }));
  await user.click(await screen.findByRole("menuitem", { name: "Tools" }));
  expect(await screen.findByText("No tools reported for this run")).toBeInTheDocument();
});

it("says Not reported by the engine in the Tools tab for one that lists no tools", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "threadTools").mockRejectedValue(new ApiFailure("unsupported", "This engine does not report its tools.", 422));
  render(<App />);
  await user.click(await screen.findByRole("button", { name: "Open a tab" }));
  await user.click(await screen.findByRole("menuitem", { name: "Tools" }));
  expect(await screen.findByRole("heading", { name: "Not reported by Claude Code" })).toBeInTheDocument();
  expect(screen.queryByText(/Couldn’t read/)).toBeNull();
});

it("redirects #/settings/tools cleanly to Plugins › MCP Servers", async () => {
  window.location.hash = "#/settings/tools";
  render(<App />);
  expect(await screen.findByRole("heading", { name: "MCP Servers" })).toBeVisible();
  await waitFor(() => expect(window.location.hash).toBe("#/plugins/mcp"));
});
