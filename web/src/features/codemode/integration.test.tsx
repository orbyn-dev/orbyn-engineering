import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../mock/api";
import type { EngineStatus, EngineTools } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import { CodeModePluginPage } from "../plugins/surfaces/BuiltinPluginPages";
import { RuntimeExtras } from "../settings/providers/workspace/providerRuntimeExtras";
import { ToolsList } from "../tools/ToolsList";

const engine = (patch: Partial<EngineStatus> = {}): EngineStatus =>
  ({ id: "claude", name: "Claude Code", tier: "native", installed: true, path: "/bin/claude", version: "2.1.318", auth: "logged_in", latest: null, support: "tested", update_command: null, sign_in_command: null, updating: false, problem: null, ...patch }) as EngineStatus;
const store = { raw: [], instances: [], disabled: false, error: null, conflict: false, save: async () => null, reload: async () => undefined };

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useWorkspace.setState({ engines: { data: [engine()], error: null, loading: false } });
});

describe("Code Mode ownership: Plugins › Code Mode only (not Settings › Providers)", () => {
  it("keeps Code Mode out of Settings › Providers › RuntimeExtras", async () => {
    render(<RuntimeExtras engine={engine()} store={store as never} onRecheck={() => undefined} onRemoved={() => undefined} />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByRole("switch", { name: "Use Code Mode" })).toBeNull();
  });

  it("renders Code Mode in CodeModePluginPage without the Planned pill once the service answers", async () => {
    const enabledDescriptor = {
      id: "code_mode",
      name: "Code Mode (PTC)",
      description: "Programmatic tool calling script execution sandbox.",
      group: "builtin",
      enabled: true,
      configurable: true,
      beta: false,
    } as never;
    const { rerender } = render(<CodeModePluginPage />);
    const disabledToggle = await screen.findByRole("switch", { name: "Claude Code" });
    expect(disabledToggle).toBeDisabled();
    expect(screen.getByText(/Enable Code Mode above/i)).toBeVisible();

    rerender(<CodeModePluginPage descriptor={enabledDescriptor} />);
    const toggle = await screen.findByRole("switch", { name: "Claude Code" });
    await waitFor(() => expect(toggle).toBeEnabled());
    expect(screen.queryByRole("switch", { name: "Use Code Mode" })).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
  });

  it("draws no Code Mode toggle and no error when the service does not offer Code Mode (every route 404)", async () => {
    mock.codeMode.setOffered(false);
    render(<CodeModePluginPage />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByRole("switch", { name: "Claude Code" })).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("has no Code Mode toggle for an engine that is not installed", () => {
    useWorkspace.setState({ engines: { data: [engine({ installed: false, path: null, version: null })], error: null, loading: false } });
    render(<CodeModePluginPage />);
    expect(screen.queryByRole("switch", { name: "Claude Code" })).toBeNull();
  });
});

describe("the Tools tab", () => {
  const tools = (names: string[]): EngineTools =>
    ({ reported: true, error: null, incomplete: false, not_reported: [], groups: [{ id: "orbyn", count: names.length, items: names.map((name) => ({ name, state: "ready", description: "x", source: null, tools: null, reason: null, detail: null, sign_in_url: null })) }] }) as unknown as EngineTools;

  it("lists the three Code Mode tools like any other, with no Planned mark", async () => {
    render(<ToolsList tools={tools(["orbyn_code_search", "orbyn_code_describe", "orbyn_code_run", "orbyn_thread_list"])} engineName="Claude Code" mode="thread" />);
    await userEvent.click(screen.getByRole("button", { name: /Orbyn/ }));
    for (const name of ["orbyn_code_search", "orbyn_code_describe", "orbyn_code_run", "orbyn_thread_list"]) {
      expect(within(screen.getByText(name).closest("li")!).queryByText("Planned")).toBeNull();
    }
    expect(screen.queryByText("Planned")).toBeNull();
  });
});
