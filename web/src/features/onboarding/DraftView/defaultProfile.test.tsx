import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { createProfilesMock } from "../../../../mock/profiles";
import type { EngineStatus, Project } from "../../../api/types";
import { DRAFT_KEY } from "../../../product/state/draftStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { setProfilesApi } from "../../profiles";
import { DraftView } from "./index";

let mock: MockApi;
const created = () => wireWrites().filter((call) => call.method === "POST" && call.path === "/api/threads");
const runs = () => wireWrites().filter((call) => /^\/api\/threads\/[^/]+\/runs$/.test(call.path));

beforeEach(() => {
  mock = installMockFetch();
  mock.handle("PUT", "/api/projects/p-app/preferences", { values: { default_engine: "codex", default_model: "project-model", disabled_engines: [] } });
  const model = (id: string, label: string) => ({ id, label, description: null, is_default: false, custom: false, options: [] });
  mock.setEngineModels("codex", {
    engine: "codex",
    source: "engine",
    checked_at: "fixture",
    error: null,
    fallback: false,
    options: [],
    agents: [],
    output_styles: [],
    models: [model("project-model", "Project model"), model("explicit", "Explicit")],
  });
  useWorkspace.setState({
    projects: { data: [{ id: "p-app", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
    engines: { data: [{ id: "codex", name: "Codex", auth: "logged_in", installed: true, capabilities: { managed: true } } as EngineStatus], loading: false, error: null },
  });
  useUi.setState({ lastModel: null, drafts: { [DRAFT_KEY]: "Fixture prompt" } });
});

afterEach(() => { setProfilesApi(null); });

it("pre-selects a startable default_profile_id on new drafts and applies it on send", async () => {
  const profiles = createProfilesMock({ defaultProfileId: "builtin:fast" });
  setProfilesApi(profiles);
  render(<DraftView projectId="p-app" />);
  expect(await screen.findByRole("button", { name: "Profile: Fast" })).toBeVisible();
  await waitFor(() => expect(screen.getByRole("button", { name: "Permissions: Auto-accept edits" })).toBeVisible());

  const user = userEvent.setup();
  const send = screen.getByRole("button", { name: "Send" });
  await waitFor(() => expect(send).toBeEnabled());
  await user.click(send);
  await waitFor(() => expect(created()).toHaveLength(1));
  await waitFor(() => expect(profiles.writes).toHaveLength(1));
  expect(profiles.writes[0]).toMatch(/^apply:thread:[^:]+:builtin:fast:ack=$/);
  await waitFor(() => expect(runs()).toHaveLength(1));
  expect(runs()[0]?.body).toEqual({ prompt: "Fixture prompt" });
});

it("does not pre-select a default profile whose engine is not startable", async () => {
  setProfilesApi(createProfilesMock({ defaultProfileId: "01j0000000000000000000a002" }));
  render(<DraftView projectId="p-app" />);
  await waitFor(() => expect(screen.getByRole("button", { name: "Send" })).toBeEnabled());
  expect(screen.queryByRole("button", { name: /^Profile:/ })).toBeNull();
  expect(screen.getByRole("button", { name: "Permissions: Full access" })).toBeVisible();
});

it("defaults fresh DraftView to Full access and sends permission_mode supervised when user picks Supervised", async () => {
  setProfilesApi(createProfilesMock());
  render(<DraftView projectId="p-app" />);
  const perms = await screen.findByRole("button", { name: "Permissions: Full access" });
  expect(perms).toBeVisible();

  const user = userEvent.setup();
  await user.click(perms);
  await user.click(await screen.findByRole("menuitemradio", { name: "Supervised" }));
  await user.keyboard("{Escape}");
  expect(screen.getByRole("button", { name: "Permissions: Supervised" })).toBeVisible();

  const send = screen.getByRole("button", { name: "Send" });
  await waitFor(() => expect(send).toBeEnabled());
  await user.click(send);
  await waitFor(() => expect(created()).toHaveLength(1));
  await waitFor(() => expect(runs()).toHaveLength(1));
  expect(runs()[0]?.body).toEqual({ prompt: "Fixture prompt", permission_mode: "supervised" });
});

it("does not override an explicit user model change during the draft", async () => {
  const profiles = createProfilesMock({ defaultProfileId: "builtin:fast" });
  setProfilesApi(profiles);
  render(<DraftView projectId="p-app" />);
  const user = userEvent.setup();
  expect(await screen.findByRole("button", { name: "Profile: Fast" })).toBeVisible();
  await waitFor(() => expect(screen.getByRole("button", { name: "Send" })).toBeEnabled());

  await user.click(screen.getByRole("button", { name: "Project model" }));
  await user.click(within(await screen.findByRole("dialog", { name: "Choose a model" })).getByRole("option", { name: /Explicit/ }));
  expect(screen.getByRole("button", { name: "Profile: Fast, edited" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Explicit" })).toBeVisible();

  await user.click(screen.getByRole("button", { name: "Send" }));
  await waitFor(() => expect(created()).toHaveLength(1));
  expect(created()[0]?.body).toMatchObject({ model: "explicit" });
  await waitFor(() => expect(runs()).toHaveLength(1));
  expect(profiles.writes).toEqual([]);
});

it("does not pre-select or apply a default profile when the active engine is unmanaged", async () => {
  mock.handle("PUT", "/api/projects/p-app/preferences", { values: { default_engine: "cursor", default_model: "cursor-model", disabled_engines: [] } });
  mock.setEngineModels("cursor", {
    engine: "cursor",
    source: "engine",
    checked_at: "fixture",
    error: null,
    fallback: false,
    options: [],
    agents: [],
    output_styles: [],
    models: [{ id: "cursor-model", label: "Cursor model", description: null, is_default: true, custom: false, options: [] }],
  });
  useWorkspace.setState({
    engines: { data: [{ id: "cursor", name: "Cursor", auth: "logged_in", installed: true, capabilities: { managed: false } } as EngineStatus], loading: false, error: null },
  });
  const profiles = createProfilesMock({ defaultProfileId: "builtin:fast" });
  setProfilesApi(profiles);
  render(<DraftView projectId="p-app" />);

  const send = screen.getByRole("button", { name: "Send" });
  await waitFor(() => expect(send).toBeEnabled());
  expect(screen.queryByRole("button", { name: /^Profile:/ })).toBeNull();
  expect(screen.queryByRole("button", { name: /^Permissions:/ })).toBeNull();

  const user = userEvent.setup();
  await user.click(send);
  await waitFor(() => expect(created()).toHaveLength(1));
  await waitFor(() => expect(runs()).toHaveLength(1));
  expect(profiles.writes).toEqual([]);
  expect(runs()[0]?.body).toEqual({ prompt: "Fixture prompt" });
});

it("keeps a created thread in the workspace when applying the default profile fails", async () => {
  const profiles = createProfilesMock({ defaultProfileId: "builtin:fast" });
  profiles.failNext("engine_unavailable");
  setProfilesApi(profiles);
  render(<DraftView projectId="p-app" />);
  expect(await screen.findByRole("button", { name: "Profile: Fast" })).toBeVisible();

  const user = userEvent.setup();
  const send = screen.getByRole("button", { name: "Send" });
  await waitFor(() => expect(send).toBeEnabled());
  await user.click(send);

  await waitFor(() => expect(created()).toHaveLength(1));
  await waitFor(() => expect(Object.keys(useWorkspace.getState().threads)).toHaveLength(1));
  expect(runs()).toHaveLength(0);
  expect(await screen.findByText(/That engine is not available/)).toBeVisible();
});
