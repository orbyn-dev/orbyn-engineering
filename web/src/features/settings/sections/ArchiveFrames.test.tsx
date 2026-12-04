import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as fixtures from "../../../../mock/fixtures";
import { api } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { ArchiveSection } from "./ArchiveSection";
import { LabsSection } from "./LabsSection";

/** Settings > Archive and Labs as the Engineer designs draw them (frames s-x-archive-delete, s-labs). */
afterEach(() => vi.restoreAllMocks());

const [base] = fixtures.threads() as [Thread];
const archived = (id: string, title: string, patch: Partial<Thread> = {}): Thread => ({ ...base, id, title, updated_at: new Date(2026, 10, 6, 9).toISOString(), ...patch });

it("s-x-archive-delete: Delete asks Delete “<title>”? with Cancel focused, says it can’t be undone, and removes the thread only on Delete thread", async () => {
  installMockFetch();
  useWorkspace.setState({ projects: { data: fixtures.projects, error: null, loading: false } });
  vi.spyOn(api, "archivedThreads").mockResolvedValue([archived("a1", "Rename project dialog", { project_id: "p-app" })]);
  const remove = vi.spyOn(api, "deleteThread").mockResolvedValue(undefined as never);
  const user = userEvent.setup();
  render(<ArchiveSection />);
  const group = await screen.findByRole("region", { name: fixtures.projects[0]?.name ?? "" });
  expect(within(group).getByText("Rename project dialog")).toBeVisible();
  expect(within(group).getByText("6 Nov")).toBeVisible();
  expect(within(group).getByRole("button", { name: "Unarchive" })).toBeVisible();
  await user.click(within(group).getByRole("button", { name: "Delete" }));
  const ask = await screen.findByRole("dialog", { name: "Delete “Rename project dialog”?" });
  expect(within(ask).getByText("The thread and its messages are removed from this computer. This can’t be undone.")).toBeVisible();
  await waitFor(() => expect(within(ask).getByRole("button", { name: "Cancel" })).toHaveFocus());
  expect(remove).not.toHaveBeenCalled();
  await user.click(within(ask).getByRole("button", { name: "Delete thread" }));
  await waitFor(() => expect(remove).toHaveBeenCalledWith("a1"));
});

it("s-labs: Labs lists the Sidebar and Legacy switches with their descriptions", () => {
  useUi.getState().setPrefs({ multilineRows: false, contextMeter: false });
  render(<LabsSection />);
  expect(screen.getByText("Sidebar")).toBeVisible();
  expect(screen.getByRole("switch", { name: "Multiline rows" })).not.toBeChecked();
  expect(screen.getByText("Let thread titles in folders wrap.")).toBeVisible();
  expect(screen.getByText("Legacy")).toBeVisible();
  expect(screen.getByRole("switch", { name: "Context window indicator" })).not.toBeChecked();
  expect(screen.getByText("Shows how full the context is, as a circle in the composer.")).toBeVisible();
  // Agent cursor in the browser, Voice input and MCP apps in threads are Planned in the design: the app has none of them.
  expect(screen.queryByText("Voice input")).toBeNull();
});
