import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { installMockFetch } from "../../../test-support";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { ChatSection } from "./ChatSection";
import { ProjectsSection } from "../projects/Projects";
import { sentEdits, preferenceWrites } from "../rows/preferenceWrites.test-support";

beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
});

it("reads and writes New threads start in at the device scope and marks device-only rows in project-scoped Chat & Threads", async () => {
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="chat"><ChatSection /></SettingsScopeProvider>);
  expect(screen.getByRole("heading", { name: "Composer & reading (this device)" })).toBeVisible();
  await user.click(await screen.findByRole("button", { name: "New threads start in" }));
  await user.click(screen.getByRole("option", { name: "A new worktree" }));
  await waitFor(() => expect(sentEdits()).toEqual([{ default_thread_env_mode: { op: "set", value: "worktree" } }]));
  expect(preferenceWrites()[0]?.scope).toEqual({});
  expect(screen.getAllByText("Applies to this device").length).toBeGreaterThanOrEqual(2);
});

it("picks the base directory with the folder browser in Projects", async () => {
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="projects"><ProjectsSection /></SettingsScopeProvider>);
  await user.click(await screen.findByRole("button", { name: "Choose…" }));
  const use = await screen.findByRole("button", { name: "Use this folder" });
  await waitFor(() => expect(use).toBeEnabled());
  await user.click(use);
  await waitFor(() => expect(sentEdits()).toEqual([{ add_project_base_directory: { op: "set", value: "/Users/dev" } }]));
  expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).startsWith("/api/fs/browse"))).toBe(true);
});
