import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as harnessApi from "../../../../api/endpoints/harness";
import { installMockFetch } from "../../../../test-support";
import { ScopeSentence } from "../../rows/ScopeSentence";
import { SettingsScopeProvider } from "../../rows/SettingsScopeContext";
import { OrbynHarnessPage } from "../OrbynHarnessPage";

function StandaloneHarness() {
  return (
    <SettingsScopeProvider section="providers">
      <h1 data-page-title>Providers &amp; Models</h1>
      <ScopeSentence />
      <OrbynHarnessPage />
    </SettingsScopeProvider>
  );
}

async function seedProfiles(extra?: Partial<harnessApi.ManagedProviderProfile>) {
  const create = (id: string) => harnessApi.upsertHarnessProfile({
    profile_id: id, name: id, model_id: "first", allowed_models: ["first"], protocol: "open_ai_chat_completions",
    url_mode: "base_url", endpoint_url: "http://127.0.0.1:11434/v1", explicit_local_trust: true, auth_mode: "none_local_trusted",
  });
  const first = { ...(await create("audit-one")), ...extra };
  const second = await create("audit-two");
  const list = vi.spyOn(harnessApi, "listHarnessProfiles").mockResolvedValue({ profiles: [first, second], local_credential_store: true });
  return { first, second, list };
}

beforeEach(() => {
  installMockFetch();
  window.location.hash = "#/settings/harness";
  Element.prototype.scrollIntoView = vi.fn();
});
afterEach(() => { vi.restoreAllMocks(); });

describe("Harness form ownership", () => {
  it("preserves preset drafts on switch and clears them on Cancel or Save provider", async () => {
    const user = userEvent.setup();
    render(<StandaloneHarness />);
    const group = within(await screen.findByRole("group", { name: "Quick-connect API provider presets" }));
    await user.click(group.getByRole("button", { name: /^Ollama\b/i }));
    const name = within(await screen.findByRole("form", { name: "Connect Ollama / Local" })).getByLabelText("Provider name");
    await user.clear(name);
    await user.type(name, "Draft A");
    await user.click(group.getByRole("button", { name: /^Anthropic\b/i }));
    await user.click(group.getByRole("button", { name: /^Ollama\b/i }));
    expect(screen.getByLabelText("Provider name")).toHaveValue("Draft A");

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await user.click(group.getByRole("button", { name: /^Ollama\b/i }));
    expect(screen.getByLabelText("Provider name")).toHaveValue("Ollama Local");
    await user.clear(screen.getByLabelText("Provider name"));
    await user.type(screen.getByLabelText("Provider name"), "Draft B");
    await user.click(screen.getByRole("button", { name: "Save provider" }));
    await user.click(await screen.findByRole("button", { name: "Add API provider" }));
    await user.click(within(screen.getByRole("group", { name: "Quick-connect API provider presets" })).getByRole("button", { name: /^Ollama\b/i }));
    expect(screen.getByLabelText("Provider name")).toHaveValue("Ollama Local");
  });

  it("preserves profile drafts across switches and avoids stale detected facts on changed endpoints", async () => {
    const user = userEvent.setup();
    await seedProfiles({ model_settings: { first: { detected: { id: "first", context_window: 8192 } } } });
    render(<StandaloneHarness />);
    await user.click(await screen.findByRole("button", { name: "Edit audit-one" }));
    await user.clear(screen.getByLabelText("Provider name"));
    await user.type(screen.getByLabelText("Provider name"), "Edited one");
    await user.clear(screen.getByLabelText("Endpoint URL"));
    await user.type(screen.getByLabelText("Endpoint URL"), "http://127.0.0.1:11435/v1");

    await user.click(screen.getByRole("button", { name: "Edit audit-two" }));
    await user.click(screen.getByRole("button", { name: "Edit audit-one" }));
    expect(screen.getByLabelText("Provider name")).toHaveValue("Edited one");
    await user.click(screen.getByRole("button", { name: "Model details" }));
    expect(screen.queryByText("Detected · 8192")).toBeNull();

    await user.clear(screen.getByLabelText("Endpoint URL"));
    await user.type(screen.getByLabelText("Endpoint URL"), "http://127.0.0.1:11434/v1");
    expect(screen.getByText("Detected · 8192")).toBeVisible();
  });

  it("locks editor switching while saving and returns focus to the saved card Edit button", async () => {
    const user = userEvent.setup();
    const { first } = await seedProfiles();
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    const save = vi.spyOn(harnessApi, "upsertHarnessProfile").mockImplementation(async () => { await gate; return { ...first, name: "Saved one" }; });
    render(<StandaloneHarness />);
    await user.click(await screen.findByRole("button", { name: "Edit audit-one" }));
    await user.clear(screen.getByLabelText("Provider name"));
    await user.type(screen.getByLabelText("Provider name"), "Saved one");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    try {
      await waitFor(() => expect(save).toHaveBeenCalledTimes(1));
      expect(screen.getByRole("button", { name: "Edit audit-two" })).toBeDisabled();
      expect(screen.getByRole("button", { name: "Add API provider" })).toBeDisabled();
      expect(screen.getByRole("form", { name: "Edit audit-one" })).toBeVisible();
    } finally { release(); }
    await screen.findByRole("article", { name: "API provider Saved one" });
    expect(screen.getByRole("button", { name: "Edit Saved one" })).toHaveFocus();
  });

  it("isolates API keys across preset/profile switches and preserves non-colliding headers", async () => {
    const user = userEvent.setup();
    const { first, second, list } = await seedProfiles();
    const bearer = (p: harnessApi.ManagedProviderProfile): harnessApi.ManagedProviderProfile => ({
      ...p, auth_mode: "bearer_key", explicit_local_trust: false, credential_status: "missing", has_credential: false,
    });
    list.mockResolvedValue({ profiles: [bearer(first), bearer(second)], local_credential_store: true });
    render(<StandaloneHarness />);

    await user.click(await screen.findByRole("button", { name: "Edit audit-one" }));
    await user.clear(screen.getByLabelText("Provider name"));
    await user.type(screen.getByLabelText("Provider name"), "Bearer Draft");
    await user.type(screen.getByLabelText("API key"), "sk-profile-secret");
    await user.click(screen.getByRole("button", { name: "Edit audit-two" }));
    expect(screen.getByLabelText("API key")).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Edit audit-one" }));
    expect(screen.getByLabelText("Provider name")).toHaveValue("Bearer Draft");
    expect(screen.getByLabelText("API key")).toHaveValue("");

    await user.click(screen.getByRole("button", { name: "Add API provider" }));
    const group = within(screen.getByRole("group", { name: "Quick-connect API provider presets" }));
    await user.click(group.getByRole("button", { name: /^Anthropic\b/i }));
    await user.type(screen.getByLabelText("API key"), "sk-ant-isolated");
    await user.click(screen.getByRole("button", { name: "Advanced" }));
    await user.click(screen.getByRole("button", { name: "Add header" }));
    await user.type(screen.getByRole("textbox", { name: "Header name 1" }), "x-env");
    await user.click(group.getByRole("button", { name: /^OpenAI\b/i }));
    expect(screen.getByLabelText("API key")).toHaveValue("");
    await user.click(group.getByRole("button", { name: /^Anthropic\b/i }));
    expect(screen.getByLabelText("API key")).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Advanced" }));
    await user.click(screen.getByRole("button", { name: "Add header" }));
    await user.type(screen.getByRole("textbox", { name: "Header name 2" }), "x-ver");
    expect(screen.getByRole("textbox", { name: "Header name 1" })).toHaveValue("x-env");
    expect(screen.getByRole("textbox", { name: "Header name 2" })).toHaveValue("x-ver");
  });

  it("discards cancelled or stale-revision drafts while keeping sibling and add-drawer drafts", async () => {
    const user = userEvent.setup();
    const { first, second, list } = await seedProfiles();
    render(<StandaloneHarness />);

    await user.click(await screen.findByRole("button", { name: "Edit audit-one" }));
    await user.clear(screen.getByLabelText("Provider name"));
    await user.type(screen.getByLabelText("Provider name"), "Edited one");

    await user.click(screen.getByRole("button", { name: "Add API provider" }));
    const presetBtn = () => within(screen.getByRole("group", { name: "Quick-connect API provider presets" })).getByRole("button", { name: /^Ollama\b/i });
    await user.click(presetBtn());
    await user.clear(screen.getByLabelText("Provider name"));
    await user.type(screen.getByLabelText("Provider name"), "Local Draft");

    await user.click(screen.getByRole("button", { name: "Edit audit-two" }));
    await user.clear(screen.getByLabelText("Provider name"));
    await user.type(screen.getByLabelText("Provider name"), "Edited two");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await user.click(screen.getByRole("button", { name: "Edit audit-two" }));
    expect(screen.getByLabelText("Provider name")).toHaveValue("audit-two");

    await user.click(screen.getByRole("button", { name: "Add API provider" }));
    await user.click(presetBtn());
    expect(screen.getByLabelText("Provider name")).toHaveValue("Local Draft");

    list.mockResolvedValue({ profiles: [{ ...first, revision: first.revision + 1 }, second], local_credential_store: true });
    await user.click(screen.getByRole("button", { name: "Project scope: All projects" }));
    const choice = screen.getAllByRole("menuitemradio").find((el) => el.textContent && el.textContent !== "All projects");
    await user.click(choice!);
    await user.click(await screen.findByRole("button", { name: "Edit audit-one" }));
    expect(screen.getByLabelText("Provider name")).toHaveValue("audit-one");
  });
});
