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

it("offers usage-limit defaults inside Thread lifecycle with crisp descriptions", async () => {
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="chat"><ChatSection /></SettingsScopeProvider>);
  expect(await screen.findByRole("switch", { name: "Snooze until limits reset" })).not.toBeChecked();
  expect(screen.getByText("Hide a thread from active lists until its provider usage limit resets.")).toBeVisible();
  expect(screen.getByText("Continue a paused thread automatically once its provider usage limit resets.")).toBeVisible();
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

it("gates Title instructions behind Name new threads automatically and disables Keep open PRs when Settle idle threads is Never", async () => {
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="chat"><ChatSection /></SettingsScopeProvider>);

  const autoTitles = await screen.findByRole("switch", { name: "Name new threads automatically" });
  expect(autoTitles).toBeChecked();
  expect(screen.getByRole("textbox", { name: "Title instructions" })).toBeVisible();
  await user.click(autoTitles);
  await waitFor(() => expect(sentEdits()).toContainEqual({ auto_thread_titles: { op: "set", value: false } }));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Title instructions" })).toBeNull());

  const keepPrs = screen.getByRole("switch", { name: "Keep threads with open pull requests" });
  expect(keepPrs).toBeEnabled();
  const settle = screen.getByRole("button", { name: "Settle idle threads" });
  await user.click(settle);
  await user.click(screen.getByRole("option", { name: "Never" }));
  await waitFor(() => expect(sentEdits()).toContainEqual({ auto_settle_after_days: { op: "set", value: null } }));
  await waitFor(() => expect(screen.getByRole("switch", { name: "Keep threads with open pull requests" })).toBeDisabled());
  expect(screen.getByRole("switch", { name: "Keep threads with open pull requests" }).closest(".setting-line")).toHaveAttribute("data-muted", "true");
});

it("keeps Keep threads with open pull requests enabled for a mixed [3, 7] project group and disables it when all members are Never", async () => {
  mock.groupProjects(["p-app", "p-site"]);
  mock.handle("PUT", "/api/projects/p-app/preferences", { values: { auto_settle_after_days: 3 } });
  mock.handle("PUT", "/api/projects/p-site/preferences", { values: { auto_settle_after_days: 7 } });
  window.location.hash = `#/settings/chat?project=${encodeURIComponent("mock:group:p-app+p-site")}`;

  const first = render(<SettingsScopeProvider section="chat"><ChatSection /></SettingsScopeProvider>);
  const settle = await screen.findByRole("button", { name: "Settle idle threads" });
  expect(settle).toHaveTextContent("Mixed");
  const keepPrs = screen.getByRole("switch", { name: "Keep threads with open pull requests" });
  expect(keepPrs).toBeEnabled();
  expect(keepPrs.closest(".setting-line")).not.toHaveAttribute("data-muted");
  first.unmount();

  // When both members in the group have auto_settle_after_days === null ("Never"), the row is disabled and muted.
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="chat"><ChatSection /></SettingsScopeProvider>);
  await user.click(await screen.findByRole("button", { name: "Settle idle threads" }));
  await user.click(screen.getByRole("option", { name: "Never" }));
  await waitFor(() => expect(screen.getByRole("switch", { name: "Keep threads with open pull requests" })).toBeDisabled());
  expect(screen.getByRole("switch", { name: "Keep threads with open pull requests" }).closest(".setting-line")).toHaveAttribute("data-muted", "true");
});

it("keeps Open Changes, Recover context automatically, and Import history under Advanced without retired controls", async () => {
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="chat"><ChatSection /></SettingsScopeProvider>);
  expect(await screen.findByRole("switch", { name: "Context window indicator" })).toBeVisible();
  expect(screen.getByRole("button", { name: "New threads start in" })).toHaveTextContent("Current checkout");
  expect(screen.getByText("Runs all commands without restrictions.")).toBeVisible();

  await user.click(screen.getByRole("button", { name: "Advanced" }));
  expect(screen.getByRole("switch", { name: "Open Changes after large turns" })).toBeVisible();
  const recovery = await screen.findByRole("switch", { name: "Recover context automatically" });
  expect(recovery).not.toBeChecked();
  await user.click(recovery);
  await waitFor(() => expect(sentEdits()).toEqual([{ context_recovery_host_trigger: { op: "set", value: true } }]));
  expect(screen.getByText("Import history")).toBeVisible();
  expect(screen.getByRole("button", { name: "Import…" })).toBeVisible();

  for (const retired of [
    "Show answers", "Render maths", "Timestamp format", "Keep checkout and branch visible",
    "Show skills in the slash menu", "Warm the next turn", "Group threads by project",
    "Continue threads after an update", "Snooze presets", "Text generators",
    "Search engine", "Open links in", "Float pages agents open", "Open links from other apps here",
  ]) {
    expect(screen.queryByText(retired), retired).toBeNull();
  }
});
