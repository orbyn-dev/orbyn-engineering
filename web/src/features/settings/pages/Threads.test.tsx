import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { installMockFetch } from "../../../test-support";
import { preferenceWrites } from "../rows/preferenceWrites.test-support";
import { seedPreference } from "../rows/seedPreference.test-support";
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
/** The row's select once the service's model list has arrived. */
const titleModel = async () => {
  const select = await screen.findByRole("button", { name: "Title model" });
  await waitFor(() => expect(select).toBeEnabled());
  return select;
};

describe("Settings › Threads › Title model", () => {
  it("draws the Title model select above the Text generators heading, starting on Automatic", async () => {
    const user = userEvent.setup();
    seedPreference(mock, "text_generation_model", "");
    render(page());
    const select = await titleModel();
    expect(select).toHaveTextContent("Automatic");
    await user.click(select);
    expect(screen.getByRole("option", { name: "Automatic" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("option", { name: "Haiku 5.5" })).toBeInTheDocument();
    await user.click(select);

    const row = select.closest(".setting-line") as HTMLElement;
    const heading = screen.getByRole("heading", { name: "Text generators" });
    expect(row.compareDocumentPosition(heading) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("lists every enabled engine's models once and shows the stored model by its label", async () => {
    const user = userEvent.setup();
    seedPreference(mock, "text_generation_model", "haiku-5-5");
    render(page());
    const select = await titleModel();
    expect(select).toHaveTextContent("Haiku 5.5");
    await user.click(select);
    const listbox = screen.getByRole("listbox");
    expect(within(listbox).getByRole("option", { name: "Haiku 5.5" })).toHaveAttribute("aria-selected", "true");
    expect(within(listbox).getByRole("option", { name: "GPT-5.2 mini" })).toBeInTheDocument();
    expect(within(listbox).getByRole("option", { name: "GPT-5.2 Codex" })).toBeInTheDocument();
    expect(within(listbox).getByRole("option", { name: "GPT-5.2 Codex Max" })).toBeInTheDocument();
    expect(within(listbox).getByRole("option", { name: "team-tuned-mini" })).toBeInTheDocument();
    // Automatic plus Claude's one model and Codex's four; OpenCode lists no models.
    expect(within(listbox).getAllByRole("option")).toHaveLength(6);
  });

  it("shows a stored model the service does not list as its own option", async () => {
    const user = userEvent.setup();
    seedPreference(mock, "text_generation_model", "custom-model");
    render(page());
    const select = await titleModel();
    expect(select).toHaveTextContent("custom-model");
    await user.click(select);
    expect(within(screen.getByRole("listbox")).getByRole("option", { name: "custom-model" })).toHaveAttribute("aria-selected", "true");
  });

  it("writes the model id and writes an empty value for Automatic through the ordinary preference save", async () => {
    const user = userEvent.setup();
    render(page());
    const select = await titleModel();
    await user.click(select);
    await user.click(screen.getByRole("option", { name: "Haiku 5.5" }));

    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    expect(preferenceWrites()[0]?.edits).toEqual({ text_generation_model: { op: "set", value: "haiku-5-5" } });
    await waitFor(() => expect(screen.getByRole("button", { name: "Title model" })).toBeEnabled());
    expect(screen.getByRole("button", { name: "Title model" })).toHaveTextContent("Haiku 5.5");

    await user.click(screen.getByRole("button", { name: "Title model" }));
    await user.click(screen.getByRole("option", { name: "Automatic" }));
    await waitFor(() => expect(preferenceWrites()).toHaveLength(2));
    expect(preferenceWrites()[1]?.edits).toEqual({ text_generation_model: { op: "set", value: "" } });
    await waitFor(() => expect(screen.getByRole("button", { name: "Title model" })).toHaveTextContent("Automatic"));
  });

  it("reads the project's list and saves the row at the selected checkout", async () => {
    mock.handle("PUT", `/api/projects/${PROJECT}/preferences`, { values: {
      text_generation_model: "composer-1",
      disabled_engines: ["claude", "codex", "opencode"],
    } });
    window.location.hash = PROJECT_HASH;
    const user = userEvent.setup();
    render(page());

    const select = await screen.findByRole("button", { name: "Title model" });
    await waitFor(() => expect(select).toHaveTextContent("Composer 1"));
    await waitFor(() => expect(select).toBeEnabled());
    await user.click(select);
    expect(within(screen.getByRole("listbox")).getByRole("option", { name: "Composer 1" })).toBeInTheDocument();
    expect(within(screen.getByRole("listbox")).queryByRole("option", { name: "Haiku 5.5" })).toBeNull();

    await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: "Automatic" }));
    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    expect(preferenceWrites()[0]).toMatchObject({
      scope: { selection: { kind: "checkout", group_key: PROJECT_GROUP, project_id: PROJECT } },
      edits: { text_generation_model: { op: "set", value: "" } },
    });
  });
});
