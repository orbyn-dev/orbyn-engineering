import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { ChatSection } from "./ChatSection";
import { GitPrsTab } from "./source-control/GitPrsTab";
import { preferenceWrites, sentEdits } from "../rows/preferenceWrites.test-support";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
});
afterEach(() => vi.restoreAllMocks());

it("offers the reference usage-limit defaults with their existing preference keys", async () => {
  const user = userEvent.setup();
  render(<ChatSection />);
  expect(await screen.findByRole("switch", { name: "Snooze until limits reset" })).not.toBeChecked();
  await user.click(screen.getByRole("switch", { name: "Resume after usage limits" }));
  await waitFor(() => expect(sentEdits()).toEqual([{ auto_resume_limited_threads: { op: "set", value: true } }]));
  const [write] = preferenceWrites();
  expect(write?.scope).toEqual({});
  expect(Object.keys(write?.if_match ?? {})).toEqual(["auto_resume_limited_threads"]);
});

it("gates guide instructions and guide model behind Review guides and defaults Guide model to Automatic", async () => {
  const user = userEvent.setup();
  render(<GitPrsTab />);
  const toggle = await screen.findByRole("switch", { name: "Review guides" });
  expect(toggle).not.toBeChecked();
  expect(screen.queryByLabelText("Guide instructions")).toBeNull();
  expect(screen.queryByText("Guide model")).toBeNull();
  await user.click(toggle);
  await waitFor(() => expect(sentEdits()).toEqual([{ review_guides_enabled: { op: "set", value: true } }]));
  expect(await screen.findByLabelText("Guide instructions")).toBeInTheDocument();
  expect(screen.getByText("Guide model")).toBeVisible();
  expect(screen.getByRole("button", { name: "Guide model" })).toHaveTextContent("Automatic");
});

it("saves Guide model cleanly when starting from a Mixed project-group state without duplicating Mixed", async () => {
  const user = userEvent.setup();
  mock.groupProjects(["p-app", "p-site"]);
  mock.handle("PUT", "/api/projects/p-app/preferences", { values: { review_guides_enabled: true, review_guide_model: "claude-sonnet" } });
  mock.handle("PUT", "/api/projects/p-site/preferences", { values: { review_guides_enabled: true, review_guide_model: "gpt-5" } });
  window.location.hash = `#/settings/source-control?project=${encodeURIComponent("mock:group:p-app+p-site")}`;

  render(
    <SettingsScopeProvider section="source-control">
      <GitPrsTab />
    </SettingsScopeProvider>,
  );

  const select = await screen.findByRole("button", { name: "Guide model" });
  expect(select).toHaveTextContent("Mixed");
  const row = select.closest(".setting-line") as HTMLElement;
  expect(row.querySelectorAll("fieldset span")).toHaveLength(1);

  await user.click(select);
  await user.click(screen.getByRole("option", { name: "Automatic" }));
  await waitFor(() => expect(sentEdits()).toContainEqual({ review_guide_model: { op: "set", value: "" } }));
});

it("drops Diff view and Ignore whitespace duplicates from Settings (they live inline in Changes)", async () => {
  useUi.getState().setPrefs({ diffLayout: "stacked", diffIgnoreWhitespace: false });
  render(<GitPrsTab />);
  expect(await screen.findByRole("button", { name: "Merge method" })).toBeVisible();
  expect(screen.queryByRole("radiogroup", { name: "Diff view" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Ignore whitespace changes" })).toBeNull();
});

it("drops the no-op Compact idle threads row and accepts no idle-compaction override", async () => {
  render(<ChatSection />);
  expect(await screen.findByRole("switch", { name: "Snooze until limits reset" })).toBeInTheDocument();
  expect(screen.queryByRole("switch", { name: "Compact idle threads" })).toBeNull();
  expect(screen.queryByRole("radiogroup", { name: "Idle compaction" })).toBeNull();
  expect(screen.queryByText(/idle compaction uses unrequested model tokens/)).toBeNull();
});

it("exposes warm next turn and context window indicator under More chat without browser link rows", async () => {
  const user = userEvent.setup();
  render(<ChatSection />);
  await user.click(screen.getByRole("button", { name: "More chat" }));
  const warm = await screen.findByRole("switch", { name: "Warm the next turn" });
  expect(warm).not.toBeChecked();
  await user.click(warm);
  await waitFor(() => expect(sentEdits()).toEqual([{ warm_next_turn: { op: "set", value: true } }]));
  expect(screen.getByRole("switch", { name: "Context window indicator" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Search engine" })).toBeNull();
  expect(screen.queryByRole("radiogroup", { name: "Open links in" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Float pages agents open" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Open links from other apps here" })).toBeNull();
  expect(screen.getByText("Idle threads and limits")).toBeVisible();
  expect(screen.getByRole("switch", { name: "Snooze until limits reset" })).toBeInTheDocument();
  expect(screen.getByRole("switch", { name: "Resume after usage limits" })).toBeInTheDocument();
});
