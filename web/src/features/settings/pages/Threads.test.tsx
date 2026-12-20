import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { installMockFetch } from "../../../test-support";
import { preferenceWrites } from "../rows/preferenceWrites.test-support";
import { ScopeSentence } from "../rows/ScopeSentence";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { ThreadsSection } from "./Threads";

let mock: MockApi;
const PROJECT = "p-app";
const PROJECT_GROUP = `mock:${PROJECT}`;
const PROJECT_HASH = `#/settings/threads?project=${PROJECT_GROUP}&checkout=${PROJECT}`;

beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
});

const page = () => <SettingsScopeProvider section="threads"><ThreadsSection /></SettingsScopeProvider>;

describe("Settings › Threads › Text generators", () => {
  it("omits the legacy standalone Title model row and uses the unified Text generators picker", async () => {
    const user = userEvent.setup();
    render(page());
    const provider = await screen.findByRole("button", { name: "Text generator provider" });
    const model = screen.getByRole("button", { name: "Text generator model" });
    expect(screen.queryByRole("button", { name: "Title model" })).toBeNull();
    expect(provider).toHaveTextContent("Claude Code");
    expect(model).toHaveTextContent("Automatic");

    await user.click(model);
    await user.click(within(screen.getByRole("listbox", { name: "Text generator model" })).getByRole("option", { name: "Haiku 5.5" }));
    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    expect(preferenceWrites()[0]?.edits).toEqual({ text_generation_models: { op: "set", value: { claude: "haiku-5-5" } } });
  });

  it("scopes Text generators to the selected checkout", async () => {
    mock.handle("PUT", `/api/projects/${PROJECT}/preferences`, { values: {
      text_generation_models: { cursor: "composer-1" },
      disabled_engines: ["claude", "codex", "opencode"],
    } });
    window.location.hash = PROJECT_HASH;
    const user = userEvent.setup();
    render(page());

    const model = await screen.findByRole("button", { name: "Text generator model" });
    await waitFor(() => expect(model).toHaveTextContent("Composer 1"));
    await user.click(model);
    expect(within(screen.getByRole("listbox", { name: "Text generator model" })).getByRole("option", { name: /Composer 1/ })).toBeInTheDocument();
    await user.click(within(screen.getByRole("listbox", { name: "Text generator model" })).getByRole("option", { name: /Automatic/ }));
    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    expect(preferenceWrites()[0]).toMatchObject({
      scope: { selection: { kind: "checkout", group_key: PROJECT_GROUP, project_id: PROJECT } },
      edits: { text_generation_models: { op: "set", value: {} } },
    });
  });

  it("explains Snooze presets in project scope and lets the user switch to All projects", async () => {
    window.location.hash = PROJECT_HASH;
    const user = userEvent.setup();
    render(
      <SettingsScopeProvider section="threads">
        <ScopeSentence />
        <ThreadsSection />
      </SettingsScopeProvider>,
    );
    expect(await screen.findByText(/Applies to this device\. Switch to All projects to edit snooze presets\./)).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Preset name" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Switch to All projects" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Preset name" })).toBeEnabled());
    expect(screen.queryByText(/Switch to All projects to edit snooze presets/)).toBeNull();
  });

  it("exposes context recovery on the project-scoped Threads page", async () => {
    const user = userEvent.setup();
    render(page());
    const recovery = await screen.findByRole("switch", { name: "Recover context automatically" });
    expect(recovery).not.toBeChecked();
    await user.click(recovery);
    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    expect(preferenceWrites()[0]?.edits).toEqual({ context_recovery_host_trigger: { op: "set", value: true } });
  });

  it("keeps Snooze presets whole-numbered, keeps drafts until the save lands, and lists duplicate names", async () => {
    mock.handle("PUT", "/api/settings", { auto_settle: { after_days: null, on_merge: false, keep_pull_requests: true },
      snooze_presets: [{ label: "Break", minutes: 5 }, { label: "Break", minutes: 10 }], title_instructions: null });
    const user = userEvent.setup();
    render(page());
    expect(await screen.findAllByText("Break")).toHaveLength(2);
    await user.type(screen.getByRole("textbox", { name: "Preset name" }), "Lunch");
    const minutes = screen.getByRole("spinbutton", { name: "Preset minutes" });
    await user.type(minutes, "1.5");
    expect(screen.getByRole("button", { name: "Add" })).toBeDisabled();
    await user.clear(minutes);
    await user.type(minutes, "45");
    mock.fail("/api/settings", 1, 500, "internal", "The service is unavailable.", "PUT");
    await user.click(screen.getByRole("button", { name: "Add" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The service is unavailable.");
    expect(screen.getByRole("textbox", { name: "Preset name" })).toHaveValue("Lunch");
    expect(minutes).toHaveValue(45);
    await user.click(screen.getByRole("button", { name: "Add" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Preset name" })).toHaveValue(""));
    expect(minutes).toHaveValue(null);
  });
});
