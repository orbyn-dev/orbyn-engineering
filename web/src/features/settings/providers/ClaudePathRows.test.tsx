import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { createEngineHostMock } from "../../../../mock/engineHost";
import type { EngineStatus } from "../../../api/types";
import type { ProviderEntry } from "../../../generated/ProviderEntry";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { setEngineHostApi } from "../../enginehost";
import { seedPreference } from "../rows/seedPreference.test-support";
import { CLAUDE_CLI_NOTE, CLAUDE_SDK_NOTE } from "./ClaudePathRows";
import { ProviderTable } from "./ProviderTable";

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
});

afterEach(() => {
  setEngineHostApi(null);
  vi.restoreAllMocks();
});

const store = {
  raw: [],
  instances: [],
  disabled: false,
  error: null,
  conflict: false,
  save: vi.fn(),
  reload: vi.fn(),
};

const claude = {
  id: "claude",
  name: "Claude Code",
  tier: "native",
  installed: true,
  path: "/bin/claude",
  version: "2.1.318",
  auth: "logged_in",
  latest: null,
  support: "tested",
  update_command: null,
  sign_in_command: null,
  updating: false,
  problem: null,
} as EngineStatus;

const entry: ProviderEntry = {
  id: "claude",
  name: "Claude Code",
  group: "in_use",
  labels: [],
  registered: true,
  openable: true,
};

type Path = "sdk" | "cli";

const putBodies = () =>
  wireWrites()
    .filter((call) => call.method === "PUT" && call.path === "/api/settings/preferences")
    .map((call) => call.body);

function show(
  path: Path = "sdk",
  open = vi.fn(),
  engine: EngineStatus = claude,
  provider: ProviderEntry = entry,
) {
  seedPreference(mock, "claude_engine_path", path);
  seedPreference(mock, "disabled_engines", []);
  render(
    <ProviderTable
      store={store}
      onOpen={open}
      onEdit={() => undefined}
      engines={[engine]}
      catalog={{ providers: [provider] }}
    />,
  );
  return open;
}

const claudeRow = () => screen.getByRole("button", { name: "Claude" }).closest("[role=row]") as HTMLElement;
const expandButton = () => screen.getByRole("button", { name: "Expand Claude runtime choices" });

it("renders a single collapsed Claude row by default with SDK badge, version, Ready, host chip, and Use Claude switch", async () => {
  setEngineHostApi(createEngineHostMock({ hosts: [{ id: "claude", name: "Claude Code", state: "running", can_retry: false }] }));
  show("sdk");

  expect(screen.getAllByRole("button", { name: "Claude" })).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Claude" }).querySelector("svg")).toBeNull();
  expect(expandButton().querySelector("svg.prov-chevron")).not.toBeNull();
  expect(screen.queryByText("Claude (SDK)")).toBeNull();
  expect(screen.queryByText("Claude (CLI)")).toBeNull();
  expect(expandButton()).not.toHaveAttribute("aria-controls");
  expect(document.getElementById("claude-runtime-panel")).toBeNull();

  const row = claudeRow();
  expect(row.parentElement).toHaveAttribute("role", "rowgroup");
  expect(within(row).getByText("SDK")).toBeVisible();
  expect(within(row).getAllByText("2.1.318")).toHaveLength(1);
  expect(within(row).getAllByText("Ready")).toHaveLength(1);
  expect(await within(row).findByText("Running")).toBeVisible();
  expect(await within(row).findByRole("switch", { name: "Use Claude" })).toBeVisible();
  expect(screen.getAllByRole("switch")).toHaveLength(1);
});

it("shows the signed-out state on the parent row", async () => {
  show("sdk", vi.fn(), { ...claude, auth: "logged_out", account: undefined }, { ...entry, labels: ["signed_out"] });
  const row = claudeRow();
  expect(within(row).getByText("Signed out")).toBeVisible();
  expect(within(row).queryByText("Ready")).toBeNull();
  expect(await within(row).findByRole("switch", { name: "Use Claude" })).toBeVisible();
});

it("opens the Claude Code page when clicking Claude without writing preferences", async () => {
  const user = userEvent.setup();
  const open = show("sdk");
  await user.click(await screen.findByRole("button", { name: "Claude" }));
  expect(open).toHaveBeenCalledExactlyOnceWith("claude");
  expect(putBodies()).toHaveLength(0);
});

it("expands the chevron to show Claude SDK and Claude CLI radio choices without version numbers", async () => {
  setEngineHostApi(createEngineHostMock({ hosts: [{ id: "claude", name: "Claude Code", state: "running", can_retry: false }] }));
  const user = userEvent.setup();
  show("sdk");

  await user.click(expandButton());
  const collapse = screen.getByRole("button", { name: "Collapse Claude runtime choices" });
  expect(collapse).toHaveAttribute("aria-controls", "claude-runtime-panel");

  const panel = document.getElementById("claude-runtime-panel") as HTMLElement;
  expect(panel).toBeVisible();
  expect(panel).toHaveAttribute("role", "row");
  expect(["rowgroup", "table"]).toContain(panel.parentElement?.getAttribute("role"));
  expect(["rowgroup", "table"]).toContain(claudeRow().parentElement?.getAttribute("role"));

  const cell = within(panel).getByRole("cell");
  expect(cell).toHaveAttribute("aria-colspan", "6");
  const group = within(cell).getByRole("radiogroup", { name: "Claude runtime path" });
  const sdk = within(group).getByRole("radio", { name: "Claude SDK" });
  const cli = within(group).getByRole("radio", { name: "Claude CLI" });

  expect(sdk).toHaveAttribute("aria-checked", "true");
  expect(cli).toHaveAttribute("aria-checked", "false");
  expect(within(sdk).getByText("Default")).toBeVisible();
  expect(within(sdk).getByText(CLAUDE_SDK_NOTE)).toBeVisible();
  expect(within(cli).getByText(CLAUDE_CLI_NOTE)).toBeVisible();
  expect(await within(sdk).findByText("Running")).toBeVisible();
  expect(within(panel).queryByText("2.1.318")).toBeNull();
  expect(within(panel).queryByText(/Update/i)).toBeNull();
});

it("switches to Claude CLI once, updates parent badge and host chip, and ignores repeat clicks", async () => {
  setEngineHostApi(createEngineHostMock({ hosts: [{ id: "claude", name: "Claude Code", state: "running", can_retry: false }] }));
  const user = userEvent.setup();
  show("sdk");

  const row = claudeRow();
  expect(await within(row).findByText("Running")).toBeVisible();

  await user.click(expandButton());
  const cli = screen.getByRole("radio", { name: "Claude CLI" });
  const sdk = screen.getByRole("radio", { name: "Claude SDK" });

  await waitFor(() => expect(cli).not.toHaveAttribute("aria-disabled", "true"));
  await user.click(cli);

  await waitFor(() => expect(putBodies()).toHaveLength(1));
  expect(putBodies()[0]).toMatchObject({
    edits: { claude_engine_path: { op: "set", value: "cli" } },
  });
  expect(cli).toHaveAttribute("aria-checked", "true");
  expect(sdk).toHaveAttribute("aria-checked", "false");
  expect(within(row).getByText("CLI")).toBeVisible();
  expect(within(row).queryByText("Running")).toBeNull();

  // Repeat click on already-active CLI writes nothing.
  await user.click(cli);
  expect(putBodies()).toHaveLength(1);
});

it("switches back to Claude SDK via click and keyboard arrow navigation", async () => {
  const user = userEvent.setup();
  show("cli");

  await user.click(expandButton());
  const cli = screen.getByRole("radio", { name: "Claude CLI" });
  const sdk = screen.getByRole("radio", { name: "Claude SDK" });

  await waitFor(() => expect(cli).toHaveAttribute("aria-checked", "true"));

  // ArrowUp from CLI moves focus to SDK and selects it.
  cli.focus();
  await user.keyboard("{ArrowUp}");
  await waitFor(() => expect(putBodies()).toHaveLength(1));
  expect(putBodies()[0]).toMatchObject({
    edits: { claude_engine_path: { op: "set", value: "sdk" } },
  });
  expect(sdk).toHaveAttribute("aria-checked", "true");
  expect(cli).toHaveAttribute("aria-checked", "false");
  expect(sdk).toHaveFocus();

  // ArrowDown from SDK moves focus to CLI and switches back.
  await user.keyboard("{ArrowDown}");
  await waitFor(() => expect(putBodies()).toHaveLength(2));
  expect(putBodies()[1]).toMatchObject({
    edits: { claude_engine_path: { op: "set", value: "cli" } },
  });
  expect(cli).toHaveAttribute("aria-checked", "true");
  expect(cli).toHaveFocus();

  // Clicking SDK switches back cleanly as well.
  await user.click(sdk);
  await waitFor(() => expect(putBodies()).toHaveLength(3));
  expect(putBodies()[2]).toMatchObject({
    edits: { claude_engine_path: { op: "set", value: "sdk" } },
  });
  expect(sdk).toHaveAttribute("aria-checked", "true");
});

it("displays an alert and preserves prior selection when saving fails", async () => {
  const user = userEvent.setup();
  show("sdk");

  await user.click(expandButton());
  const sdk = screen.getByRole("radio", { name: "Claude SDK" });
  const cli = screen.getByRole("radio", { name: "Claude CLI" });
  await waitFor(() => expect(cli).not.toHaveAttribute("aria-disabled", "true"));

  const inner = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    if (input === "/api/settings/preferences" && init?.method === "PUT") {
      return new Response(
        JSON.stringify({ code: "settings_conflict", message: "Settings changed. Reload before saving." }),
        { status: 409 },
      );
    }
    return inner(input, init);
  });

  await user.click(cli);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Settings changed. Reload before saving.");
  expect(sdk).toHaveAttribute("aria-checked", "true");
  expect(cli).toHaveAttribute("aria-checked", "false");
});

it("displays an alert when reading the Claude path fails and preserves default selection", async () => {
  const user = userEvent.setup();
  const inner = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    if (
      input === "/api/settings/preferences/query"
      && typeof init?.body === "string"
      && init.body.includes("claude_engine_path")
    ) {
      return new Response(JSON.stringify({ message: "Preference read failed." }), { status: 500 });
    }
    return inner(input, init);
  });

  render(
    <ProviderTable
      store={store}
      onOpen={() => undefined}
      onEdit={() => undefined}
      engines={[claude]}
      catalog={{ providers: [entry] }}
    />,
  );

  await user.click(expandButton());
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("The server answered 500.");
  expect(screen.getByRole("radio", { name: "Claude SDK" })).toHaveAttribute("aria-checked", "true");
  expect(screen.getByRole("radio", { name: "Claude CLI" })).toHaveAttribute("aria-checked", "false");
});

it("toggles Use Claude without modifying claude_engine_path", async () => {
  const user = userEvent.setup();
  show("sdk");

  const toggle = await screen.findByRole("switch", { name: "Use Claude" });
  await waitFor(() => expect(toggle).toBeEnabled());
  await user.click(toggle);

  await waitFor(() => expect(putBodies()).toHaveLength(1));
  expect(putBodies()[0]).toMatchObject({
    edits: { disabled_engines: { op: "set", value: ["claude"] } },
  });
  expect(putBodies()[0]).not.toMatchObject({
    edits: { claude_engine_path: expect.anything() },
  });
});
