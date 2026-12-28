import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { engineTools } from "../../../mock/fixtures";
import { createLibraryMock } from "../../../mock/library";
import { api } from "../../api/client";
import { setLibraryApi } from "../library";
import { ToolsTab } from "./ToolsTab";

afterEach(() => {
  setLibraryApi(null);
  vi.restoreAllMocks();
});

it("opens Library inside Tools, targets the current terminal and returns to the expanded report", async () => {
  const user = userEvent.setup();
  const insert = vi.fn(() => true);
  setLibraryApi(createLibraryMock());
  vi.spyOn(api, "threadTools").mockResolvedValue(engineTools("claude"));
  render(<ToolsTab threadId="current" engine="claude" typeIntoTerminal={insert} />);
  await user.click(await screen.findByRole("button", { name: "Details for postgres-dev" }));
  await user.click(await screen.findByRole("button", { name: "Library" }));
  expect(screen.queryByRole("region", { name: "Your MCP servers" })).toBeNull();
  expect(await screen.findByRole("button", { name: "Import" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Export" })).toBeVisible();
  await user.click(screen.getByRole("tab", { name: /^Personal/ }));
  await user.click(await screen.findByRole("button", { name: /^Test one package/ }));
  await user.click(screen.getByRole("button", { name: "Insert into the terminal line" }));
  const dialog = within(await screen.findByRole("dialog"));
  await dialog.findByTestId("rendered");
  expect(insert).not.toHaveBeenCalled();
  await user.click(dialog.getByRole("button", { name: "Insert into the terminal line" }));
  await dialog.findByText(/Press Enter there/);
  expect(insert).toHaveBeenCalledWith("current", "npm test -- 'auth'");
  await user.click(dialog.getByRole("button", { name: "Close" }));
  await user.click(screen.getByRole("button", { name: "Back to Tools" }));
  expect(screen.getByRole("button", { name: "Library" })).toHaveFocus();
  expect(screen.getByText("Command not found: pg-mcp")).toBeVisible();
  expect(screen.queryByRole("tablist", { name: "Library" })).toBeNull();
});

it("keeps Tools available without a Library entry on an older service", async () => {
  setLibraryApi(createLibraryMock({ fixtures: null }));
  vi.spyOn(api, "threadTools").mockResolvedValue(engineTools("claude"));
  render(<ToolsTab threadId="current" engine="claude" typeIntoTerminal={vi.fn()} />);
  expect(await screen.findByRole("region", { name: "Your MCP servers" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Library" })).toBeNull();
});
