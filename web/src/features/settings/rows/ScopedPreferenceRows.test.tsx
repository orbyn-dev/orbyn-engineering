import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { ScopedPreferencesResult } from "../../../generated/ScopedPreferencesResult";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { PreferenceGroups } from "./PreferenceRows";
import { SettingsScopeProvider } from "./SettingsScopeContext";
import type { PreferenceRow } from "./preferenceTypes";
import { sentEdits } from "./preferenceWrites.test-support";

/** The two rows issue #1121 failed on: a number field and a switch, in the General section's order. */
const ROWS: PreferenceRow[] = [
  { key: "automatic_git_fetch_minutes", title: "Git fetch interval", description: "Background git fetch period" },
  { key: "enable_provider_update_checks", title: "Check providers for updates" },
];
/** What the service says, one message per field, so the text names the row that failed too. */
const GIT_FETCH_REFUSED = "The shortest background interval is 1 minute.";
const DESKTOP_ONLY_REFUSED = "This action is only available in the desktop app.";
let mock: MockApi;

const storedValue = (key: string) => {
  const read = mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: [key] });
  return (read.body as ScopedPreferencesResult).rows[0]?.value;
};
/** The row that draws a title, so a message can be asserted against the row that should own it. */
const rowOf = (title: string) => screen.getByText(title, { selector: ".setting-line-title" }).closest(".setting-line") as HTMLElement;

beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
});

describe("a failed preference save says so on the row that failed", () => {
  it("draws the failure on the later row that failed, not on the first row", async () => {
    const user = userEvent.setup();
    render(<PreferenceGroups groups={[{ title: "", rows: ROWS }]} />);
    const toggle = await screen.findByRole("switch", { name: "Check providers for updates" });
    mock.fail("/api/settings/preferences", 1, 403, "desktop_required", DESKTOP_ONLY_REFUSED, "PUT");
    await user.click(toggle);

    // The negative half is the point: the other row must stay clean, so a message that merely
    // appears somewhere on the page, or in a shared slot above the group, fails here.
    const failedRow = rowOf("Check providers for updates");
    expect(await within(failedRow).findByRole("alert")).toHaveTextContent(DESKTOP_ONLY_REFUSED);
    expect(within(rowOf("Git fetch interval")).queryByRole("alert")).toBeNull();
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(sentEdits().map((edits) => Object.keys(edits))).toEqual([["enable_provider_update_checks"]]);
    expect(storedValue("enable_provider_update_checks")).toBe(true);
  });

  it("draws a failure on the first row there too, and never on the second row", async () => {
    const user = userEvent.setup();
    render(<PreferenceGroups groups={[{ title: "", rows: ROWS }]} />);
    const field = await screen.findByRole("spinbutton", { name: "Git fetch interval" });
    await user.clear(field);
    await user.type(field, "9");
    mock.fail("/api/settings/preferences", 1, 400, "invalid_input", GIT_FETCH_REFUSED, "PUT");
    await user.tab();

    const failedRow = rowOf("Git fetch interval");
    expect(await within(failedRow).findByRole("alert")).toHaveTextContent(GIT_FETCH_REFUSED);
    expect(within(rowOf("Check providers for updates")).queryByRole("alert")).toBeNull();
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(storedValue("automatic_git_fetch_minutes")).toBe(5);
  });

  it("keeps a failed draft and retries that edit only on request", async () => {
    const user = userEvent.setup();
    render(<PreferenceGroups groups={[{ title: "", rows: ROWS }]} />);
    const field = await screen.findByRole("spinbutton", { name: "Git fetch interval" });
    await user.clear(field);
    await user.type(field, "9");
    mock.fail("/api/settings/preferences", 1, 503, "unavailable", "Temporarily offline.", "PUT");
    await user.tab();
    const row = within(rowOf("Git fetch interval"));
    expect(await row.findByRole("alert")).toHaveTextContent("Temporarily offline.");
    expect(field).toHaveValue(9);
    expect(storedValue("automatic_git_fetch_minutes")).toBe(5);
    await user.click(row.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(row.getByRole("status")).toHaveTextContent("Saved"));
    expect(storedValue("automatic_git_fetch_minutes")).toBe(9);
    expect(sentEdits()).toHaveLength(2);
    expect(sentEdits()[1]).toEqual(sentEdits()[0]);
  });

  it("offers a read after a revision conflict without replaying the write", async () => {
    const user = userEvent.setup();
    render(<PreferenceGroups groups={[{ title: "", rows: ROWS }]} />);
    const toggle = await screen.findByRole("switch", { name: "Check providers for updates" });
    mock.fail("/api/settings/preferences", 1, 409, "conflict", "Changed elsewhere.", "PUT");
    await user.click(toggle);
    const row = within(rowOf("Check providers for updates"));
    await user.click(await row.findByRole("button", { name: "Reload" }));
    await waitFor(() => expect(toggle).toBeEnabled());
    expect(sentEdits()).toHaveLength(1);
    expect(storedValue("enable_provider_update_checks")).toBe(true);
  });

  it("keeps each failed draft when another row fails", async () => {
    const user = userEvent.setup();
    render(<PreferenceGroups groups={[{ title: "", rows: ROWS }]} />);
    const toggle = await screen.findByRole("switch", { name: "Check providers for updates" });
    mock.fail("/api/settings/preferences", 1, 403, "desktop_required", DESKTOP_ONLY_REFUSED, "PUT");
    await user.click(toggle);
    expect(await within(rowOf("Check providers for updates")).findByRole("alert")).toBeVisible();

    const field = screen.getByRole("spinbutton", { name: "Git fetch interval" });
    await user.clear(field);
    await user.type(field, "9");
    mock.fail("/api/settings/preferences", 1, 400, "invalid_input", GIT_FETCH_REFUSED, "PUT");
    await user.tab();

    expect(await within(rowOf("Git fetch interval")).findByRole("alert")).toHaveTextContent(GIT_FETCH_REFUSED);
    expect(within(rowOf("Check providers for updates")).getByRole("alert")).toHaveTextContent(DESKTOP_ONLY_REFUSED);
    expect(screen.getAllByRole("alert")).toHaveLength(2);
    expect(toggle).not.toBeChecked();
    expect(field).toHaveValue(9);

    await user.click(within(rowOf("Git fetch interval")).getByRole("button", { name: "Retry" }));
    const retry = within(rowOf("Check providers for updates")).getByRole("button", { name: "Retry" });
    await waitFor(() => expect(retry).toBeEnabled());
    expect(storedValue("automatic_git_fetch_minutes")).toBe(9);
    expect(storedValue("enable_provider_update_checks")).toBe(true);
    expect(screen.getByRole("switch")).not.toBeChecked();
    await user.click(retry);
    await waitFor(() => expect(storedValue("enable_provider_update_checks")).toBe(false));
    expect(sentEdits()[3]).toEqual(sentEdits()[0]);
  });
});

describe("quiet provenance in All projects scope", () => {
  const SCOPED: PreferenceRow[] = [{ key: "auto_pull", title: "Automatically pull", description: "Keep tracked branches up to date" }];

  it("omits Default text and the Layers icon button in All projects when there are no overrides", async () => {
    render(
      <SettingsScopeProvider section="source-control">
        <PreferenceGroups groups={[{ title: "", rows: SCOPED }]} />
      </SettingsScopeProvider>,
    );
    await screen.findByRole("switch", { name: "Automatically pull" });
    const row = rowOf("Automatically pull");
    expect(within(row).queryByText("Default")).toBeNull();
    expect(row.querySelector(".setting-inheritance-actions .icon-btn")).toBeNull();
  });

  it("shows full inheritance UI in All projects when a project overrides the setting", async () => {
    mock.handle("PUT", "/api/projects/p-app/preferences", { values: { auto_pull: true } });
    render(
      <SettingsScopeProvider section="source-control">
        <PreferenceGroups groups={[{ title: "", rows: SCOPED }]} />
      </SettingsScopeProvider>,
    );
    await screen.findByRole("switch", { name: "Automatically pull" });
    const row = rowOf("Automatically pull");
    expect(row.querySelector(".setting-inheritance-actions .icon-btn")).not.toBeNull();
    expect(within(row).getByText("Default")).toBeVisible();
  });

  it("shows full inheritance UI when a specific project is selected", async () => {
    window.location.hash = "#/settings/source-control?project=mock%3Ap-app&checkout=p-app";
    render(
      <SettingsScopeProvider section="source-control">
        <PreferenceGroups groups={[{ title: "", rows: SCOPED }]} />
      </SettingsScopeProvider>,
    );
    await screen.findByRole("switch", { name: "Automatically pull" });
    const row = rowOf("Automatically pull");
    expect(row.querySelector(".setting-inheritance-actions .icon-btn")).not.toBeNull();
    expect(within(row).getByText("Default")).toBeVisible();
  });
});

describe("post-save merging and stable input identity", () => {
  const countCalls = (method: string, path: string) =>
    vi.mocked(fetch).mock.calls.filter(([url, init]) => String(url) === path && (init?.method ?? "GET") === method).length;

  it("merges PUT response directly with 0 redundant post-save query refetches", async () => {
    const user = userEvent.setup();
    render(<PreferenceGroups groups={[{ title: "", rows: ROWS }]} />);
    const toggle = await screen.findByRole("switch", { name: "Check providers for updates" });
    expect(toggle).toBeChecked();

    const queriesBeforeSave = countCalls("POST", "/api/settings/preferences/query");
    const revisionBefore = useUi.getState().preferencesRevision;

    await user.click(toggle);
    await waitFor(() => expect(within(rowOf("Check providers for updates")).getByRole("status")).toHaveTextContent("Saved"));

    expect(toggle).not.toBeChecked();
    expect(countCalls("PUT", "/api/settings/preferences")).toBe(1);
    expect(countCalls("POST", "/api/settings/preferences/query")).toBe(queriesBeforeSave);
    expect(useUi.getState().preferencesRevision).toBe(revisionBefore + 1);
  });

  it("falls back to reloading when PUT returns a partial response missing the edited row", async () => {
    const user = userEvent.setup();
    render(<PreferenceGroups groups={[{ title: "", rows: ROWS }]} />);
    const toggle = await screen.findByRole("switch", { name: "Check providers for updates" });
    const queriesBeforeSave = countCalls("POST", "/api/settings/preferences/query");

    const through = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementationOnce(async (input, init) => {
      const response = await through(input, init);
      const body = (await response.json()) as ScopedPreferencesResult;
      return new Response(JSON.stringify({ catalog: body.catalog, rows: [] }), { status: 200 });
    });

    await user.click(toggle);
    await waitFor(() => expect(countCalls("POST", "/api/settings/preferences/query")).toBe(queriesBeforeSave + 1));
    await waitFor(() => expect(toggle).not.toBeChecked());
  });

  it("keeps the same input element mounted and preserves focus across save", async () => {
    const user = userEvent.setup();
    const rows: PreferenceRow[] = [
      {
        key: "automatic_git_fetch_minutes",
        title: "Git fetch interval",
        render: (value, save) => (
          <input
            aria-label="Git fetch interval"
            defaultValue={String(value ?? "")}
            onKeyDown={(event) => {
              if (event.key === "Enter") save(Number(event.currentTarget.value));
            }}
          />
        ),
      },
      { key: "branch_name_prefix", title: "Branch prefix" },
    ];
    render(<PreferenceGroups groups={[{ title: "", rows }]} />);
    const customInput = await screen.findByRole("textbox", { name: "Git fetch interval" });
    const plainInput = screen.getByRole("textbox", { name: "Branch prefix" });

    // Edit plain text input, save via blur, and verify DOM identity stays stable.
    await user.clear(plainInput);
    await user.type(plainInput, "work");
    await user.click(customInput);
    await waitFor(() => expect(within(rowOf("Branch prefix")).getByRole("status")).toHaveTextContent("Saved"));
    expect(screen.getByRole("textbox", { name: "Branch prefix" })).toBe(plainInput);
    expect(plainInput).toHaveValue("work");

    // Explicit Reset resets the controlled draft back to default.
    await user.click(screen.getByRole("button", { name: "Reset Branch prefix to default" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Branch prefix" })).toHaveValue("feat"));

    // Focus stays on the custom input when a save completes while it holds focus.
    await user.clear(customInput);
    await user.type(customInput, "12{Enter}");
    await waitFor(() => expect(within(rowOf("Git fetch interval")).getByRole("status")).toHaveTextContent("Saved"));
    expect(screen.getByRole("textbox", { name: "Git fetch interval" })).toBe(customInput);
    expect(customInput).toHaveFocus();
  });

  it("preserves active focused typing across external updates and resets custom unsaved drafts on Reset", async () => {
    const user = userEvent.setup();
    const rows: PreferenceRow[] = [
      {
        key: "automatic_git_fetch_minutes",
        title: "Git fetch interval",
        render: (value, save) => (
          <>
            <input aria-label="Git fetch interval" defaultValue={String(value ?? "")} />
            <button
              type="button"
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => save(15)}
            >
              Apply interval
            </button>
          </>
        ),
      },
      { key: "branch_name_prefix", title: "Branch prefix" },
    ];
    render(<PreferenceGroups groups={[{ title: "", rows }]} />);
    const plainInput = await screen.findByRole("textbox", { name: "Branch prefix" });

    // Start typing in Branch prefix without blurring; simulate another row's PUT returning an updated Branch prefix row.
    await user.clear(plainInput);
    await user.type(plainInput, "in-progress");
    expect(plainInput).toHaveFocus();

    const through = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementationOnce(async (input, init) => {
      const response = await through(input, init);
      const body = (await response.json()) as ScopedPreferencesResult;
      const externalRow = (mock.handle("POST", "/api/settings/preferences/query", {
        scope: {},
        keys: ["branch_name_prefix"],
      }).body as ScopedPreferencesResult).rows[0]!;
      return new Response(
        JSON.stringify({
          catalog: body.catalog,
          rows: [...body.rows, { ...externalRow, value: "server-other", revision: "rev-external" }],
        }),
        { status: 200 },
      );
    });

    await user.click(screen.getByRole("button", { name: "Apply interval" }));
    await waitFor(() => expect(within(rowOf("Git fetch interval")).getByRole("status")).toHaveTextContent("Saved"));
    // Active focused typing is not clobbered by the background row update.
    expect(plainInput).toHaveFocus();
    expect(plainInput).toHaveValue("in-progress");

    // Custom uncontrolled draft resets cleanly when the user clicks Reset.
    const customInput = screen.getByRole("textbox", { name: "Git fetch interval" });
    await user.clear(customInput);
    await user.type(customInput, "999");
    expect(customInput).toHaveValue("999");
    await user.click(screen.getByRole("button", { name: "Reset Git fetch interval to default" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Git fetch interval" })).toHaveValue("5"));
  });
});
