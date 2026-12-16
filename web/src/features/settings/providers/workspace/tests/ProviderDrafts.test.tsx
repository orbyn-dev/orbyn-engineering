import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { wire, wireWrites } from "../../../../../wire.test-support";
import { ProvidersSection } from "../../Providers";

/** Pass 620 P0 draft preservation: unsent Config, Behavior/role, executable and Connections endpoint edits survive Recheck,
 * Recheck all, model refresh and window refocus; nothing is auto-written. */
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  mock.reset("providers");
  useConnection.setState({ offline: false });
  useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "Orbyn App" }, { id: "p-two", name: "Second" }] as never, error: null, loading: false } });
  await useWorkspace.getState().refreshEngines();
});
afterEach(() => {
  useConnection.setState({ offline: false });
});

/** POST reads (preference queries, config preview) are not writes. */
const mutations = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query") && !call.path.endsWith("/config/preview"));
const providerNav = () => screen.getByRole("navigation", { name: "Providers" });
const openProvider = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  await screen.findByRole("table", { name: "Providers" });
  await user.click(within(providerNav()).getByRole("button", { name }));
  return screen.findByRole("heading", { name: new RegExp(`^${name}`) });
};
const openTab = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  await user.click(await screen.findByRole("tab", { name }));
  return screen.findByRole("tabpanel");
};
/** Window refocus in the shell: AWAKE plus the quick workspace load and an engine read; here those are driven directly. */
const refocus = async () => {
  window.dispatchEvent(new Event("focus"));
  await useWorkspace.getState().refreshAll({ quick: true });
  await useWorkspace.getState().refreshEngines();
};
const recheckAll = async (user: ReturnType<typeof userEvent.setup>) => {
  const before = wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).length;
  await user.click(screen.getByRole("button", { name: "Recheck all" }));
  await waitFor(() => expect(wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).length).toBeGreaterThan(before));
  await waitFor(() => expect(screen.getByRole("button", { name: "Recheck all" })).toBeEnabled());
};
const recheckHeader = async (user: ReturnType<typeof userEvent.setup>) => {
  const before = wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).length;
  await user.click(screen.getByRole("button", { name: "Recheck" }));
  await waitFor(() => expect(wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).length).toBeGreaterThan(before));
};

describe("unsent provider workspace drafts survive refreshes", () => {
  it("keeps a Config edit and preview across Recheck, window refocus, model refresh and Recheck all without writing", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    expect(await screen.findByText("Ownership is an explicit choice")).toBeVisible();
    await user.click(screen.getByRole("radio", { name: /Edit supported profile/ }));
    const model = await screen.findByRole("textbox", { name: "Model value" });
    await user.clear(model);
    await user.type(model, "gpt-6-max");
    await user.click(screen.getByRole("button", { name: "Preview changes" }));
    await screen.findByRole("table", { name: "Preview changes" });
    const expectDraft = async () => {
      expect(await screen.findByRole("table", { name: "Preview changes" })).toBeVisible();
      expect(screen.getByRole("radio", { name: /Edit supported profile/ })).toBeChecked();
      expect(screen.getByRole("textbox", { name: "Model value" })).toHaveValue("gpt-6-max");
    };

    await recheckHeader(user);
    await expectDraft();
    await refocus();
    await expectDraft();
    expect(mutations()).toEqual([]);

    // Model refresh lives on Models; switching tabs remounts Config, and the draft must return.
    await openTab(user, "Models");
    const modelBefore = wire().filter((call) => call.path.includes("/engines/codex/models") && call.path.includes("refresh=true")).length;
    await user.click((await screen.findAllByRole("button", { name: "Refresh models" }))[0]!);
    await waitFor(() => expect(wire().filter((call) => call.path.includes("/engines/codex/models") && call.path.includes("refresh=true")).length).toBeGreaterThan(modelBefore));
    await openTab(user, "Config");
    await expectDraft();

    // Recheck all runs from the index; the provider page unmounts and returns with the same unsent preview.
    await user.click(within(providerNav()).getByRole("button", { name: "All providers" }));
    await recheckAll(user);
    await openProvider(user, "Codex");
    await openTab(user, "Config");
    await expectDraft();
    expect(mutations()).toEqual([]);
  });

  it("keeps Behavior and role-default drafts across Recheck, refocus, model refresh and Recheck all without writing", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Pi");
    await openTab(user, "Behavior");
    await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    await user.selectOptions(screen.getByRole("combobox", { name: "Account default thinking" }), "low");
    const slug = await screen.findByLabelText("Role slug");
    await user.type(slug, "builder");
    await user.selectOptions(screen.getByRole("combobox", { name: "Role default model" }), "example/atlas-mini");
    await user.selectOptions(screen.getByRole("combobox", { name: "Role default effort" }), "high");
    const expectDraft = async () => {
      await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
      await waitFor(() => expect(screen.getByRole("combobox", { name: "Account default thinking" })).toHaveValue("low"));
      expect(screen.getByLabelText("Role slug")).toHaveValue("builder");
      expect(screen.getByRole("combobox", { name: "Role default model" })).toHaveValue("example/atlas-mini");
      expect(screen.getByRole("combobox", { name: "Role default effort" })).toHaveValue("high");
    };

    await recheckHeader(user);
    await expectDraft();
    await refocus();
    await expectDraft();
    expect(mutations()).toEqual([]);

    await openTab(user, "Models");
    const modelBefore = wire().filter((call) => call.path.includes("/engines/pi/models") && call.path.includes("refresh=true")).length;
    await user.click((await screen.findAllByRole("button", { name: "Refresh models" }))[0]!);
    await waitFor(() => expect(wire().filter((call) => call.path.includes("/engines/pi/models") && call.path.includes("refresh=true")).length).toBeGreaterThan(modelBefore));
    await openTab(user, "Behavior");
    await expectDraft();

    await user.click(within(providerNav()).getByRole("button", { name: "All providers" }));
    await recheckAll(user);
    await openProvider(user, "Pi");
    await openTab(user, "Behavior");
    await expectDraft();
    expect(mutations()).toEqual([]);
  });

  it("keeps an unsent executable path across window refocus and engine refresh, and discards it on Close", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Antigravity");
    await user.click((await screen.findAllByRole("button", { name: "Locate executable" }))[0]!);
    const dialog = await screen.findByRole("dialog", { name: "Locate executable" });
    const input = within(dialog).getByRole("textbox", { name: "Executable path" });
    await user.clear(input);
    await user.type(input, "/Users/dev/bin/agy-typed");

    await refocus();
    expect(await screen.findByRole("dialog", { name: "Locate executable" })).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Executable path" })).toHaveValue("/Users/dev/bin/agy-typed");
    expect(mutations()).toEqual([]);

    // Recheck from the dialog refreshes readiness and keeps the dialog and its unsent path open.
    const readinessBefore = wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).length;
    await user.click(within(screen.getByRole("dialog", { name: "Locate executable" })).getByRole("button", { name: "Recheck" }));
    await waitFor(() => expect(wire().filter((call) => call.path.includes("/readiness") && call.path.includes("refresh=true")).length).toBeGreaterThan(readinessBefore));
    expect(await screen.findByRole("dialog", { name: "Locate executable" })).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Executable path" })).toHaveValue("/Users/dev/bin/agy-typed");
    expect(mutations()).toEqual([]);

    // Explicit Close cancels the draft; reopening starts from the resolved executable again.
    await user.click(within(screen.getByRole("dialog", { name: "Locate executable" })).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog", { name: "Locate executable" })).toBeNull();
    await user.click((await screen.findAllByRole("button", { name: "Locate executable" }))[0]!);
    const reopened = await screen.findByRole("dialog", { name: "Locate executable" });
    expect(within(reopened).getByRole("textbox", { name: "Executable path" })).toHaveValue("/Users/dev/.local/bin/agy");
    expect(mutations()).toEqual([]);
  });

  it("keeps a Connections endpoint edit and its binding confirmation across window refocus, with no write until Bind", async () => {
    const user = userEvent.setup();
    mock.reset("providers-binding");
    await useWorkspace.getState().refreshEngines();
    render(<ProvidersSection />);
    await openProvider(user, "OpenCode");
    await openTab(user, "Connections");
    await user.click(await screen.findByRole("button", { name: "Edit OpenCode · Work" }));
    const editor = await screen.findByRole("dialog", { name: "Edit OpenCode · Work" });
    const url = within(editor).getByRole("textbox", { name: "Server URL" });
    await user.clear(url);
    await user.type(url, "https://gateway.example.com/v1");

    await refocus();
    expect(await screen.findByRole("dialog", { name: "Edit OpenCode · Work" })).toBeVisible();
    expect(within(screen.getByRole("dialog", { name: "Edit OpenCode · Work" })).getByRole("textbox", { name: "Server URL" })).toHaveValue("https://gateway.example.com/v1");
    expect(mutations()).toEqual([]);

    await waitFor(() => expect(within(screen.getByRole("dialog", { name: "Edit OpenCode · Work" })).getByRole("button", { name: "Save" })).toBeEnabled());
    await user.click(within(screen.getByRole("dialog", { name: "Edit OpenCode · Work" })).getByRole("button", { name: "Save" }));
    const bind = await screen.findByRole("dialog", { name: "Send OPENAI_API_KEY to a new endpoint?" });
    expect(within(bind).getByText(/is bound to api\.example\.com\. The new endpoint is gateway\.example\.com/)).toBeVisible();
    await refocus();
    expect(await screen.findByRole("dialog", { name: "Send OPENAI_API_KEY to a new endpoint?" })).toBeVisible();
    expect(mutations()).toEqual([]);

    // Cancel keeps the saved endpoint, closes both dialogs and drops the unsent edit.
    await user.click(within(screen.getByRole("dialog", { name: "Send OPENAI_API_KEY to a new endpoint?" })).getByRole("button", { name: /Cancel · keep api\.example\.com/ }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(mutations()).toEqual([]);
    await user.click(await screen.findByRole("button", { name: "Edit OpenCode · Work" }));
    const reopened = await screen.findByRole("dialog", { name: "Edit OpenCode · Work" });
    expect(within(reopened).getByRole("textbox", { name: "Server URL" })).toHaveValue("https://api.example.com/v1");
  });
});
