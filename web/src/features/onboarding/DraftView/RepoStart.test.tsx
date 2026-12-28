import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { createReposMock } from "../../../../mock/repos";
import type { EngineModels, EngineStatus } from "../../../api/types";
import { api } from "../../../api/client";
import { useConnection } from "../../../product/state/connection";
import { useModelStore } from "../../../product/state/modelStore";
import { DEFAULT_CREW_GLOBAL, useCrewProfiles } from "../../crew/home/crewProfileStore";
import { toWireProjectProfile } from "../../crew/home/crewProfileCodec";
import { setReposApi } from "../../repos";
import { installMockFetch } from "../../../test-support";
import { RepoStart } from "./RepoStart";

const model = (id: string, label: string, isDefault = false) => ({ id, label, description: null, is_default: isDefault, custom: false, options: [] });
const claudeModels: EngineModels = {
  favorites: [],
  engine: "claude", source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [model("opus", "Opus 5.5", true), model("sonnet", "Sonnet 5.5")],
};
const cursorModels: EngineModels = {
  favorites: [],
  engine: "cursor", source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [model("composer-2", "Composer 2", true)],
};
let mock: MockApi;
beforeEach(() => {
  // The repository dialog's engine control is the composer's own picker: its model list is the model store's,
  // read from the faked service rather than replaced in the test.
  mock = installMockFetch();
  mock.setEngineModels("claude", claudeModels);
  mock.setEngineModels("cursor", cursorModels);
  useModelStore.setState({ byEngine: { claude: claudeModels, cursor: cursorModels }, loading: {}, errors: {} });
});

afterEach(() => { setReposApi(null); window.location.hash = ""; });

const claude = { id: "claude", name: "Claude Code", installed: true, capabilities: { managed: true } } as EngineStatus;
const cursor = { id: "cursor", name: "Cursor", installed: true, capabilities: { managed: true, permission_modes: ["no_approvals", "auto", "full_access"] } } as unknown as EngineStatus;
const draw = (engine = claude, onModel = vi.fn(), onAccess = vi.fn(), access: "supervised" | "full_access" = "supervised") =>
  render(<RepoStart project={{ id: "p1", name: "orbyn" }} engines={[claude, cursor]} engine={engine} model="opus" access={access} onModel={onModel} onAccess={onAccess} />);

it("draws nothing, and no error, when the service answers the repository list with 404", async () => {
  const fetching = vi.fn(async () => new Response(JSON.stringify({ code: "not_found", message: "No such route." }), { status: 404 }));
  vi.stubGlobal("fetch", fetching);
  const { container } = draw();
  await waitFor(() => expect(fetching).toHaveBeenCalledTimes(1));
  await act(async () => { await Promise.resolve(); });
  expect(container).toBeEmptyDOMElement();
  vi.unstubAllGlobals();
});

it("draws nothing for a project with one repository, which keeps today's New thread", async () => {
  setReposApi(createReposMock({ repositories: [{ ...(await import("../../../../mock/repos")).repoFixtures()[0]! }] }));
  const { container } = draw();
  await act(async () => { await Promise.resolve(); });
  expect(container).toBeEmptyDOMElement();
});

it("opens the repository dialog with the composer's own engine and permission, and starts with them", async () => {
  const repos = createReposMock();
  setReposApi(repos);
  draw();
  const user = userEvent.setup();
  const trigger = await screen.findByRole("button", { name: "4 repositories" });
  expect(trigger).not.toHaveAttribute("aria-label");
  await user.click(trigger);
  const dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
  expect(within(dialog).getByText("Model")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Opus 5.5" })).toBeVisible();
  expect(within(dialog).getByText("Permission")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Permissions: Supervised" })).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(repos.writes).toHaveLength(1));
  expect(repos.starts).toEqual([{ engine: "claude", model: "opus", permission_mode: "supervised" }]);
});

it("passes an explicit empty effort reset through repository creation", async () => {
  const repos = createReposMock();
  setReposApi(repos);
  render(<RepoStart project={{ id: "p1", name: "orbyn" }} engines={[claude]} engine={claude} model="opus"
    effort="" overridden access="supervised" onModel={vi.fn()} onAccess={vi.fn()} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "4 repositories" }));
  await user.click(await screen.findByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(repos.starts).toHaveLength(1));
  expect(repos.starts[0]).toMatchObject({ engine: "claude", model: "opus", effort: "" });
});

it("hands a picked engine back to the composer and the next start uses it", async () => {
  const onModel = vi.fn();
  const repos = createReposMock();
  setReposApi(repos);
  draw(claude, onModel);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "4 repositories" }));
  const dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
  await user.click(within(dialog).getByRole("button", { name: "Opus 5.5" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  await user.click(within(picker).getByRole("button", { name: "Cursor" }));
  await user.click(within(picker).getByRole("option", { name: /Composer 2/ }));
  expect(onModel).toHaveBeenCalledWith({ engine: "cursor", model: "composer-2" });
});

it("dims the permission modes an engine that never asks does not offer, with the reason, and picks only an offered one", async () => {
  const onAccess = vi.fn();
  setReposApi(createReposMock());
  draw(cursor, vi.fn(), onAccess, "full_access");
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "4 repositories" }));
  const dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
  expect(within(dialog).getByText(/Cursor does not ask before acting, so Supervised and Auto-accept edits are not available here/)).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Permissions: Full access" }));
  const menu = await screen.findByRole("menu", { name: "Composer options" });
  expect(within(menu).getByRole("menuitemradio", { name: "Supervised" })).toHaveAttribute("aria-disabled", "true");
  await user.click(within(menu).getByRole("menuitemradio", { name: "Supervised" }));
  expect(onAccess).not.toHaveBeenCalled();
  await user.click(within(dialog).getByRole("button", { name: "Permissions: Full access" }));
  await user.click(within(await screen.findByRole("menu", { name: "Composer options" })).getByRole("menuitemradio", { name: "Auto" }));
  expect(onAccess).toHaveBeenCalledWith("auto");
});

it("shows the visible Unmanaged word in the repository dialog's permission slot for an engine Orbyn cannot ask", async () => {
  const kiro = {
    id: "kiro", name: "Kiro", installed: true,
    capabilities: { managed: false, permission_modes: ["supervised"], approvals: false, skill_delivery: [] },
  } as unknown as EngineStatus;
  setReposApi(createReposMock());
  draw(kiro);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "4 repositories" }));
  const dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
  expect(within(dialog).getByText("Unmanaged", { selector: ".unmanaged-label" })).toBeVisible();
  expect(within(dialog).queryByRole("button", { name: /^Permissions:/ })).toBeNull();
});

it("says Orbyn cannot ask for a non-Cursor engine in the repository dialog", async () => {
  const kiro = {
    id: "kiro", name: "Kiro", installed: true,
    capabilities: { managed: false, permission_modes: ["no_approvals", "auto", "full_access"], approvals: false, skill_delivery: [] },
  } as unknown as EngineStatus;
  setReposApi(createReposMock());
  draw(kiro);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "4 repositories" }));
  const dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
  expect(within(dialog).getByText("Orbyn cannot ask before Kiro acts. Supervised and Auto-accept edits are not available here.")).toBeVisible();
  expect(within(dialog).queryByText(/sandbox/i)).toBeNull();
});

it("uses Chief as the only multi-repository contact and keeps mentions literal", async () => {
  useConnection.setState({ crewPreview: true });
  const readyProfile = {
    ...useCrewProfiles.getState().getProjectProfile("p1"),
    status: "ready" as const,
  };
  mock.crewChannel.handle(
    "PUT",
    "/api/crew/projects/p1/profile",
    { ...toWireProjectProfile(readyProfile, DEFAULT_CREW_GLOBAL), default_thread_mode: "team",
      roster: [{ id: "chief", enabled: true, provider: "claude", model: "opus", effort: "high" }] },
  );
  useCrewProfiles.setState({
    global: structuredClone(DEFAULT_CREW_GLOBAL),
    projects: { p1: readyProfile },
  });

  const repos = createReposMock();
  setReposApi(repos);
  const startRunSpy = vi.spyOn(api, "startRun");
  const original = globalThis.fetch;
  const fetchSpy = vi.fn<typeof fetch>((input, init) => {
    if (String(input).includes("/preferences")) return Promise.resolve(Response.json([{ key: "disabled_engines", value: [] }]));
    if (String(input).includes("/channel/post")) return Promise.resolve(Response.json({ target: { kind: "cos_direct" } }));
    return original(input, init);
  });
  vi.stubGlobal("fetch", fetchSpy);

  draw();
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "4 repositories" }));
  const dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
  expect(within(dialog).getByText("Chief of Staff")).toBeVisible();
  expect(await within(dialog).findByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true");
  expect(within(dialog).getByRole("tab", { name: "Solo" })).toHaveAttribute("aria-selected", "false");
  expect(dialog.querySelector("[data-model-trigger]")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Opus 5.5" })).toBeVisible();
  await user.type(within(dialog).getByRole("textbox", { name: "First message" }), "@Builder fix login");
  await user.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));

  await waitFor(() => expect(repos.writes).toHaveLength(1));
  expect(repos.starts[0]).not.toHaveProperty("message");
  await waitFor(() => expect(startRunSpy).toHaveBeenCalledWith(expect.any(String), "@Builder fix login", []));
  expect(
    fetchSpy.mock.calls.some(([url]) => String(url).includes("/channel/post")),
  ).toBe(true);
});

it("forwards effort, options, and conditional default sentinel only on Chief's engine in RepoStart", async () => {
  const repos = createReposMock();
  setReposApi(repos);
  const chiefCrew = {
    crewEnabled: true,
    chief: { mode: "team" as const, engine: "claude", model: "opus", effort: "high", options: { service_tier: "priority" } },
    status: "ready" as const,
    mode: "team" as const,
    loading: false,
    setupBlocked: false,
    blockedMessage: "",
    modeToggle: <span />,
    setupBanner: null,
    isBlockedFor: () => false,
    preflightCheck: async () => null,
    rememberForThread: () => {},
    routeChannelPost: async () => "admit" as const,
  };

  const user = userEvent.setup();
  const { rerender, unmount } = render(
    <RepoStart
      project={{ id: "p1", name: "orbyn" }}
      engines={[claude, cursor]}
      engine={claude}
      model={null}
      effort={null}
      options={{}}
      access="supervised"
      crew={chiefCrew}
      onModel={vi.fn()}
      onAccess={vi.fn()}
    />,
  );
  await user.click(await screen.findByRole("button", { name: "4 repositories" }));
  let dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
  await user.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(repos.starts).toHaveLength(1));
  expect(repos.starts[0]).toEqual({ engine: "claude", model: "default", effort: "", permission_mode: "supervised" });

  // Clearing effort while keeping Chief's model still clears Chief's effort when overridden=true.
  rerender(
    <RepoStart
      project={{ id: "p1", name: "orbyn" }}
      engines={[claude, cursor]}
      engine={claude}
      model="opus"
      effort={null}
      options={{}}
      overridden
      access="supervised"
      crew={chiefCrew}
      onModel={vi.fn()}
      onAccess={vi.fn()}
    />,
  );
  await user.click(await screen.findByRole("button", { name: "4 repositories" }));
  dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
  await user.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(repos.starts).toHaveLength(2));
  expect(repos.starts[1]).toEqual({ engine: "claude", model: "opus", effort: "", permission_mode: "supervised" });

  // Switching off Chief's engine with no explicit model must send model: null (never "default").
  rerender(
    <RepoStart
      project={{ id: "p1", name: "orbyn" }}
      engines={[claude, cursor]}
      engine={cursor}
      model={null}
      effort="off"
      options={{ service_tier: "priority" }}
      access="full_access"
      crew={chiefCrew}
      onModel={vi.fn()}
      onAccess={vi.fn()}
    />,
  );
  await user.click(await screen.findByRole("button", { name: "4 repositories" }));
  dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
  await user.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(repos.starts).toHaveLength(3));
  expect(repos.starts[2]).toEqual({
    engine: "cursor",
    model: null,
    effort: "off",
    options: { service_tier: "priority" },
    permission_mode: "full_access",
  });
  unmount();
});
