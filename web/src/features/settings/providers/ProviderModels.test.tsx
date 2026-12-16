import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import type { EngineStatus } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { ProviderDetail } from "./ProviderDetail";

const engine = { id: "claude", name: "Claude Code", tier: "native", installed: true, version: "2.1.318", latest: null, auth: "logged_in", path: "/opt/claude",
  capabilities: {}, support: "tested", update_command: null, sign_in_command: null, updating: false, problem: null } as unknown as EngineStatus;
const store = { instances: [], raw: [], disabled: false, save: async () => null } as never;

afterEach(() => {
  useConnection.setState({ crewPreview: false });
});

it("limits the OpenCode detail page to its reported facts and models", async () => {
  installMockFetch();
  useConnection.setState({ crewPreview: true });
  const opencode = { ...engine, id: "opencode", name: "OpenCode", tier: "acp", path: "/opt/opencode", version: "2.2.5", support: "unknown" } as EngineStatus;
  render(<ProviderDetail engine={opencode} store={store} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getByText("2.2.5")).toBeVisible();
  expect(screen.getByText("/opt/opencode")).toBeVisible();
  expect(screen.getByText("Models", { selector: "p" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Remove OpenCode" })).toBeNull();
  expect(screen.queryByText("Limited support")).toBeNull();
  expect(screen.queryByText("OpenCode 1.x has limited support; upgrade to 2.0+ for full tool support")).toBeNull();
  expect(screen.getByText("Crew tiers")).toBeVisible();
  expect(screen.getByText("Crew tier mapping in Settings › Crew.")).toBeVisible();
  // The mapping is built in Settings › Crew, so its link is live and no Planned mark is drawn beside it.
  expect(screen.getByRole("button", { name: "Open Settings › Crew" })).toBeEnabled();
  expect(screen.queryByText("Planned")).toBeNull();
});

it("opens Crew tiers from the OpenCode page", async () => {
  installMockFetch();
  useConnection.setState({ crewPreview: true });
  window.location.hash = "";
  const user = userEvent.setup();
  const opencode = { ...engine, id: "opencode", name: "OpenCode", tier: "acp", path: "/opt/opencode", version: "2.2.5", support: "unknown" } as EngineStatus;
  render(<ProviderDetail engine={opencode} store={store} onBack={() => undefined} onEdit={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Open Settings › Crew" }));
  expect(window.location.hash).toBe("#/settings/crew");
});

it("leaves out Crew tiers on OpenCode while Crew Preview is off", () => {
  installMockFetch();
  useConnection.setState({ crewPreview: false });
  const opencode = { ...engine, id: "opencode", name: "OpenCode", tier: "acp", path: "/opt/opencode", version: "2.2.5", support: "unknown" } as EngineStatus;
  render(<ProviderDetail engine={opencode} store={store} onBack={() => undefined} onEdit={() => undefined} />);
  // The tier read and its Settings page answer only while Crew is on, so the row is not drawn to a page this device lacks.
  expect(screen.queryByText("Crew tiers")).toBeNull();
  expect(screen.queryByRole("button", { name: "Open Settings › Crew" })).toBeNull();
});

it("keeps Remove on a named OpenCode instance, but not on the built-in OpenCode", async () => {
  installMockFetch();
  const mine = { ...engine, id: "opencode-work", instance_of: "opencode", name: "OpenCode work", tier: "acp", path: "/opt/opencode", version: "2.2.5", support: "unknown" } as EngineStatus;
  const withInstance = { instances: [{ id: "opencode-work" }], raw: [{ id: "opencode-work" }], disabled: false, save: async () => null } as never;
  render(<ProviderDetail engine={mine} store={withInstance} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getByRole("button", { name: "Remove OpenCode work" })).toBeVisible();
});

it("puts only the service's OpenCode compatibility warning above its facts", () => {
  installMockFetch();
  const message = "OpenCode 1.13 runs with limited support: some of what Orbyn offers is left out.";
  const opencode = { ...engine, id: "opencode", name: "OpenCode", tier: "acp", version: "1.13.2", support: "below_minimum",
    compatibility: { status: "unsupported", message } } as EngineStatus;
  render(<ProviderDetail engine={opencode} store={store} onBack={() => undefined} onEdit={() => undefined} />);
  const warning = screen.getByText(message);
  expect(warning.compareDocumentPosition(screen.getByText("Version")) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(screen.getAllByText(message)).toHaveLength(1);
});

it("provider-opencode: draws the older OpenCode with its limited-support pill, 1.x note, banner, facts, models and Crew tiers", async () => {
  installMockFetch();
  useConnection.setState({ crewPreview: true });
  const message = "OpenCode 1.13 runs with limited support: some of what Orbyn offers is left out.";
  const opencode = { ...engine, id: "opencode", name: "OpenCode", tier: "acp", path: "/usr/local/bin/opencode", version: "1.13.2", support: "below_minimum",
    compatibility: { status: "unsupported", message } } as EngineStatus;
  render(<ProviderDetail engine={opencode} store={store} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getByText("OpenCode", { selector: "h2" })).toBeVisible();
  const banner = screen.getByText(message);
  expect(banner.compareDocumentPosition(screen.getByText("Version")) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  const pill = screen.getByText("Limited support").closest(".native-status-pill");
  expect(pill).toBeVisible();
  expect(pill).toHaveClass("native-status-pill", "native-status-pill-waiting");
  expect(screen.getByText("OpenCode 1.x has limited support; upgrade to 2.0+ for full tool support")).toBeVisible();
  expect(screen.getByText("1.13.2")).toBeVisible();
  expect(screen.getByRole("button", { name: "Check for update" })).toBeVisible();
  expect(screen.getAllByText("Login")[0]).toBeVisible();
  expect(screen.getAllByText("Signed in")[0]).toBeVisible();
  expect(screen.getByText("Location")).toBeVisible();
  expect(screen.getByText("/usr/local/bin/opencode")).toBeVisible();
  expect(screen.getByText("Models", { selector: "p" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Add custom model" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Refresh OpenCode models" })).toBeVisible();
  expect(screen.getByText("Crew tiers")).toBeVisible();
  expect(screen.getByText("Crew tier mapping in Settings › Crew.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Open Settings › Crew" })).toBeEnabled();
  // A built-in OpenCode has no Remove.
  expect(screen.queryByRole("button", { name: "Remove OpenCode" })).toBeNull();
});

it("probes OpenCode 1.x against the 2.0.0 minimum even without a manifest warning, and shows muted Version not reported when unreadable", () => {
  installMockFetch();
  const oneX = { ...engine, id: "opencode", name: "OpenCode", tier: "acp", version: "1.13.2", support: "unknown" } as EngineStatus;
  const first = render(<ProviderDetail engine={oneX} store={store} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getByText("1.13.2")).toBeVisible();
  const pill = screen.getByText("Limited support").closest(".native-status-pill");
  expect(pill).toBeVisible();
  expect(pill).toHaveClass("native-status-pill", "native-status-pill-waiting");
  expect(screen.getByText("OpenCode 1.x has limited support; upgrade to 2.0+ for full tool support")).toBeVisible();
  expect(screen.queryByText(/runs with limited support/)).toBeNull();
  first.unmount();

  installMockFetch();
  const vPrefixed = { ...engine, id: "opencode", name: "OpenCode", tier: "acp", version: "v1.13.2", support: "unknown" } as EngineStatus;
  const second = render(<ProviderDetail engine={vPrefixed} store={store} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getByText("Limited support").closest(".native-status-pill")).toHaveClass("native-status-pill", "native-status-pill-waiting");
  expect(screen.getByText("OpenCode 1.x has limited support; upgrade to 2.0+ for full tool support")).toBeVisible();
  second.unmount();

  installMockFetch();
  const unreadable = { ...engine, id: "opencode", name: "OpenCode", tier: "acp", version: null, support: "unknown" } as EngineStatus;
  render(<ProviderDetail engine={unreadable} store={store} onBack={() => undefined} onEdit={() => undefined} />);
  const notReported = screen.getByText("Version not reported");
  expect(notReported).toBeVisible();
  expect(notReported).toHaveClass("t3");
  expect(screen.queryByText("Unknown")).toBeNull();
  expect(screen.queryByText("Limited support")).toBeNull();
  expect(screen.queryByText("OpenCode 1.x has limited support; upgrade to 2.0+ for full tool support")).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
});

async function seedCustomModels(mock: ReturnType<typeof installMockFetch>) {
  const read = mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["custom_models"] }).body as { catalog: { version: string }; rows: { revision: string }[] };
  mock.handle("PUT", "/api/settings/preferences", { scope: {}, membership_version: read.catalog.version, if_match: { custom_models: read.rows[0]?.revision },
    edits: { custom_models: { op: "set", value: [{ engine: "claude", id: "wide", label: "sonnet-wide" }, { engine: "claude", id: "fast", label: "haiku-fast" }] } } });
}

it("gives only custom models arrows, disabled at the ends, and a Remove that is always there", async () => {
  const mock = installMockFetch();
  await seedCustomModels(mock);
  const user = userEvent.setup();
  render(<ProviderDetail engine={engine} store={store} onBack={() => undefined} onEdit={() => undefined} />);
  await screen.findByRole("switch", { name: "Show sonnet-wide" });
  expect(screen.queryByRole("button", { name: "Move Claude Sonnet up" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Remove Claude Sonnet" })).toBeNull();
  expect(screen.getByRole("button", { name: "Move sonnet-wide up" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Move sonnet-wide down" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Move haiku-fast down" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Remove sonnet-wide" })).toBeVisible();
  const rows = () => screen.getAllByRole("switch").map((item) =>
    item.getAttribute("aria-label")
    ?? item.getAttribute("aria-labelledby")?.split(/\s+/).map((id) => document.getElementById(id)?.textContent ?? "").join(" ").trim()
    ?? "");
  expect(rows().slice(-2)).toEqual(["Show sonnet-wide", "Show haiku-fast"]);
  await user.click(screen.getByRole("button", { name: "Move sonnet-wide down" }));
  await waitFor(() => expect(rows().slice(-2)).toEqual(["Show haiku-fast", "Show sonnet-wide"]));
  await user.click(screen.getByRole("button", { name: "Remove haiku-fast" }));
  await waitFor(() => expect(screen.queryByRole("switch", { name: "Show haiku-fast" })).toBeNull());
  expect(within(document.body).getByRole("switch", { name: "Show sonnet-wide" })).toBeVisible();
});

it("says which binary couldn't run, in the service's own words, with Check again", async () => {
  installMockFetch();
  render(<ProviderDetail engine={{ ...engine, problem: "This engine did not respond." }} store={store} onBack={() => undefined} onEdit={() => undefined} />);
  const banner = (await screen.findByText("Couldn’t run /opt/claude. This engine did not respond.")).closest<HTMLElement>("[role=alert]")!;
  expect(within(banner).getByRole("button", { name: "Check again" })).toBeVisible();
});

it("shows only the service's sentence for a failed or signed-out start, not the path before it", async () => {
  installMockFetch();
  const issue = { kind: "failed" as const, message: "Couldn’t run Kiro. The program exited with code 1.", at: "2026-11-22T10:00:00Z" };
  render(<ProviderDetail engine={{ ...engine, problem: "exited with code 1", start_issue: issue }} store={store} onBack={() => undefined} onEdit={() => undefined} />);
  const banner = (await screen.findByText("Couldn’t run Kiro. The program exited with code 1.")).closest<HTMLElement>("[role=alert]")!;
  expect(banner.textContent).not.toContain("/opt/claude");
  expect(within(banner).getByRole("button", { name: "Check again" })).toBeVisible();
  expect(screen.queryByText(/Couldn’t run \/opt\/claude/)).toBeNull();
});

it("install-remove-blocked: says which thread runs on the engine and offers it, instead of a Remove that would fail", async () => {
  installMockFetch();
  window.location.hash = "";
  const user = userEvent.setup();
  useWorkspace.setState({ threads: { t1: { id: "t1", title: "Fix login redirect", engine: "claude", active_run: { id: "r1" } } as never } });
  try {
    const removable = { ...engine, tier: "acp" } as EngineStatus;
    render(<ProviderDetail engine={removable} store={store} onBack={() => undefined} onEdit={() => undefined} />);
    expect(screen.getByRole("button", { name: "Providers" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Claude Code" })).toBeVisible();
    expect(screen.getByText("Remove", { selector: ".setting-line-title" })).toBeVisible();
    expect(await screen.findByText("A thread is running on Claude Code: “Fix login redirect”. Stop it, then remove it.")).toBeVisible();
    const remove = screen.getByRole("button", { name: "Remove Claude Code" });
    expect(remove).toHaveTextContent("Remove…");
    expect(remove).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Open thread" }));
    expect(window.location.hash).toBe("#/threads/t1");
  } finally {
    useWorkspace.setState({ threads: {} });
  }
});

it("install-remove: asks once, in the design's words, before removing an engine", async () => {
  installMockFetch().reset("empty");
  useWorkspace.setState({ threads: {} });
  const onBack = vi.fn();
  const user = userEvent.setup();
  render(<ProviderDetail engine={{ ...engine, tier: "acp" } as EngineStatus} store={store} onBack={onBack} onEdit={() => undefined} />);
  expect(screen.getByRole("button", { name: "Providers" })).toBeVisible();
  expect(screen.getByRole("heading", { name: "Claude Code" })).toBeVisible();
  expect(screen.getByText("Remove", { selector: ".setting-line-title" })).toBeVisible();
  expect(await screen.findByText("Removes this engine from Orbyn. Its sign-in and sessions stay with the engine.")).toBeVisible();
  const remove = screen.getByRole("button", { name: "Remove Claude Code" });
  expect(remove).toHaveTextContent("Remove…");
  expect(remove).toHaveClass("set-remove");
  await user.click(remove);
  const dialog = await screen.findByRole("dialog", { name: "Remove Claude Code?" });
  expect(within(dialog).getByText("It leaves Orbyn’s list. Its sign-in and sessions stay with the engine.")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeVisible();
  const confirm = within(dialog).getByRole("button", { name: "Remove" });
  expect(confirm).toHaveClass("btn-danger");
  await user.click(confirm);
  await waitFor(() => expect(wireWrites()).toContainEqual({ method: "DELETE", path: "/api/engines/custom/claude" }));
  await waitFor(() => expect(onBack).toHaveBeenCalledTimes(1));
});

it("shows Crew tiers on Claude Code and Codex when Crew Preview is on, and omits it when off", async () => {
  const user = userEvent.setup();
  const codex = { ...engine, id: "codex", name: "Codex", version: "0.166.0", path: "/opt/codex" } as EngineStatus;

  for (const target of [engine, codex]) {
    installMockFetch();
    useConnection.setState({ crewPreview: true });
    window.location.hash = "";
    const on = render(<ProviderDetail engine={target} store={store} onBack={() => undefined} onEdit={() => undefined} />);
    expect(screen.getByText("Crew tiers")).toBeVisible();
    expect(screen.getByText("Crew tier mapping in Settings › Crew.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Open Settings › Crew" }));
    expect(window.location.hash).toBe("#/settings/crew");
    on.unmount();

    installMockFetch();
    useConnection.setState({ crewPreview: false });
    const off = render(<ProviderDetail engine={target} store={store} onBack={() => undefined} onEdit={() => undefined} />);
    expect(screen.queryByText("Crew tiers")).toBeNull();
    expect(screen.queryByRole("button", { name: "Open Settings › Crew" })).toBeNull();
    off.unmount();
  }
});
