import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { navigate } from "../../../../../product/state/route";
import { wireWrites } from "../../../../../wire.test-support";
import { SettingsScopeProvider } from "../../../rows/SettingsScopeContext";
import { ProviderIndex } from "../ProviderIndex";
import { ConnectionsArea } from "../areas/providerConnectionsArea";
import { installProvidersMockLifecycle, makeCodexEngine, makeEngine, makeInstanceStore } from "./test-support";

const GROUP = "mock:group:p-app+p-site", noop = () => undefined;
const mock = installProvidersMockLifecycle();
afterEach(() => { vi.unstubAllGlobals(); });
const engines = [makeEngine({ id: "claude", name: "Claude Code" }), makeCodexEngine(), makeEngine({ id: "cursor", name: "Cursor", tier: "acp" })];
const sw = (name: string) => screen.getByRole("switch", { name });
const puts = () => wireWrites().filter((c) => c.path === "/api/settings/preferences");
const seedGroup = (appOff: string[], siteOff: string[]) => {
  mock.groupProjects(["p-app", "p-site"]);
  mock.handle("PUT", "/api/projects/p-app/preferences", { values: { disabled_engines: appOff } });
  mock.handle("PUT", "/api/projects/p-site/preferences", { values: { disabled_engines: siteOff } });
  navigate({ name: "settings", section: "providers", selection: { kind: "project_group", group_key: GROUP } });
};
const renderIndex = () => render(<SettingsScopeProvider section="providers"><ProviderIndex engines={engines} catalog={null} store={makeInstanceStore()} onEditInstance={noop} offline={false} checking={false} epoch={0} onOpen={noop} onAddProvider={noop} onRecheckAll={async () => undefined} /></SettingsScopeProvider>);

describe("UX-744: mixed multi-project provider in-use rollup", () => {
  it("shows unanimous OFF/ON, mixed checkbox with Space focus preservation, and sends set_disabled_engine", async () => {
    const user = userEvent.setup();
    seedGroup(["claude"], ["claude"]);
    const view = renderIndex();
    await waitFor(() => expect(sw("Use Claude Code")).toBeEnabled());
    expect(sw("Use Claude Code")).toHaveAttribute("aria-checked", "false");
    expect(sw("Use Codex")).toHaveAttribute("aria-checked", "true");
    view.unmount();
    seedGroup([], []);
    const view2 = renderIndex();
    await waitFor(() => expect(sw("Use Claude Code")).toHaveAttribute("aria-checked", "true"));
    expect(sw("Use Codex")).toHaveAttribute("aria-checked", "true");
    view2.unmount();
    seedGroup(["claude", "codex"], ["claude"]);
    renderIndex();
    await waitFor(() => expect(sw("Use Claude Code")).toBeEnabled());
    expect(sw("Use Claude Code")).toHaveAttribute("aria-checked", "false");
    const codex = screen.getByRole("checkbox", { name: "Use Codex" });
    expect(codex).toHaveAttribute("aria-checked", "mixed");
    expect(screen.queryByRole("switch", { name: "Use Codex" })).toBeNull();
    expect(within(codex.closest("td")!).getByText("Mixed")).toBeVisible();
    expect(sw("Use Cursor")).toHaveAttribute("aria-checked", "true");
    codex.focus();
    await user.keyboard(" ");
    const switched = await screen.findByRole("switch", { name: "Use Codex" });
    await waitFor(() => expect(switched).toHaveAttribute("aria-checked", "true"));
    expect(switched).toHaveFocus();
    expect((puts().at(-1)?.body as { edits: Record<string, unknown> }).edits.disabled_engines).toEqual({ op: "set_disabled_engine", engine: "codex", disabled: false });
    expect(sw("Use Claude Code")).toHaveAttribute("aria-checked", "false");
  });
  it("renders unanimous OFF and Mixed accurately on ConnectionsArea account switches", async () => {
    const user = userEvent.setup(), base = makeEngine({ id: "claude", name: "Claude Code" }), work = makeEngine({ id: "claude_work", name: "Claude Code · Work", instance_of: "claude", account: "w@corp.test" }), personal = makeEngine({ id: "claude_personal", name: "Claude Code · Personal", instance_of: "claude", account: "p@me.test" });
    const store = makeInstanceStore({ instances: [{ id: "claude_work", driver: "claude", name: "Work", enabled: true }, { id: "claude_personal", driver: "claude", name: "Personal", enabled: true }] });
    seedGroup(["claude_work", "claude_personal"], ["claude_work"]);
    render(<SettingsScopeProvider section="providers"><ConnectionsArea engine={base} engines={[base, work, personal]} instances={store.instances} store={store} limited={false} offline={false} focusSignInToken={0} onRecheck={noop} onEditInstance={noop} onAddAccount={noop} onAddProvider={noop} /></SettingsScopeProvider>);
    await waitFor(() => expect(sw("Use Claude Code · Work")).toBeEnabled());
    expect(sw("Use Claude Code · Work")).toHaveAttribute("aria-checked", "false");
    const personalMixed = screen.getByRole("checkbox", { name: "Use Claude Code · Personal" });
    expect(personalMixed).toHaveAttribute("aria-checked", "mixed");
    expect(within(personalMixed.closest(".pw-account-head")!).getByText("Mixed")).toBeVisible();
    await user.click(personalMixed);
    await waitFor(() => expect(sw("Use Claude Code · Personal")).toHaveAttribute("aria-checked", "true"));
    expect(sw("Use Claude Code · Work")).toHaveAttribute("aria-checked", "false");
  });
  it("disables controls on read failure, recovers via Retry on read/500/409, and clears stale error on scope switch", async () => {
    const user = userEvent.setup(), prevFetch = globalThis.fetch;
    seedGroup(["claude", "codex"], ["claude"]);
    let [failQuery, saveReply] = [true, null as null | { status: number; code: string; message: string }];
    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      const body = typeof init?.body === "string" ? init.body : "";
      if (String(url) === "/api/settings/preferences/query" && body.includes("disabled_engines") && failQuery) { failQuery = false; return new Response(JSON.stringify({ code: "internal", message: "Read failed." }), { status: 500 }); }
      if (String(url) === "/api/settings/preferences" && (init?.method ?? "GET") === "PUT" && body.includes("disabled_engines") && saveReply) { const r = saveReply; saveReply = null; return new Response(JSON.stringify({ code: r.code, message: r.message }), { status: r.status }); }
      return prevFetch(url, init);
    }));
    renderIndex();
    const alert = await waitFor(() => { const found = screen.getAllByRole("alert").find((el) => !el.closest(".pw-defaults-card")); expect(found).toBeDefined(); return found!; });
    expect(alert).toHaveTextContent("Read failed.");
    for (const name of ["Use Claude Code", "Use Codex", "Use Cursor"]) { expect(sw(name)).toBeDisabled(); expect(sw(name)).toHaveAttribute("aria-checked", "false"); }
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(sw("Use Claude Code")).toBeEnabled());
    saveReply = { status: 500, code: "internal", message: "Save failed." };
    await user.click(screen.getByRole("checkbox", { name: "Use Codex" }));
    const saveAlert = await waitFor(() => { const found = screen.getAllByRole("alert").find((el) => !el.closest(".pw-defaults-card")); expect(found).toBeDefined(); return found!; });
    await user.click(within(saveAlert).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(sw("Use Codex")).toHaveAttribute("aria-checked", "true"));
    expect(screen.queryAllByRole("alert").filter((el) => !el.closest(".pw-defaults-card"))).toHaveLength(0);
    saveReply = { status: 409, code: "settings_conflict", message: "Settings changed." };
    await user.click(sw("Use Cursor"));
    const putsBefore = puts().length;
    const conflictAlert = await waitFor(() => { const found = screen.getAllByRole("alert").find((el) => !el.closest(".pw-defaults-card")); expect(found).toBeDefined(); return found!; });
    await user.click(within(conflictAlert).getByRole("button", { name: "Retry" }));
    await waitFor(() => { expect(screen.queryAllByRole("alert").filter((el) => !el.closest(".pw-defaults-card"))).toHaveLength(0); expect(sw("Use Cursor")).toBeEnabled(); });
    expect(puts().length).toBe(putsBefore);
    saveReply = { status: 500, code: "internal", message: "Stale error." };
    await user.click(sw("Use Cursor"));
    const staleAlert = await waitFor(() => { const found = screen.getAllByRole("alert").find((el) => !el.closest(".pw-defaults-card")); expect(found).toBeDefined(); return found!; });
    expect(staleAlert).toHaveTextContent("Stale error.");
    act(() => navigate({ name: "settings", section: "providers", selection: { kind: "checkout", group_key: GROUP, project_id: "p-site" } }));
    await waitFor(() => expect(screen.queryAllByRole("alert").filter((el) => !el.closest(".pw-defaults-card"))).toHaveLength(0));
    await waitFor(() => expect(sw("Use Codex")).toBeEnabled());
  });
});
