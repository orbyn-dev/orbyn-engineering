import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../mock/api";
import { createEngineHostMock } from "../../../mock/engineHost";
import type { AppUpdateStatus } from "../../generated/AppUpdateStatus";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { setEngineHostApi } from "../enginehost";
import { TextGenerators } from "./pages/TextGenerators";
import { SettingsScopeProvider } from "./rows/SettingsScopeContext";
import { SettingsPage } from "./SettingsPage";

/**
 * The Settings frames that change at a narrow window: textgen-narrow,
 * textgen-project-own-narrow, update-tracks-narrow and redact-settings-narrow.
 * The repo has no layout in jsdom, so each width renders the real screen and
 * the media/container rule that stacks it is read from the stylesheet source,
 * scoped to its own block.
 */
let mock: MockApi;

const PROJECT = "p-app";
const PROJECT_GROUP = `mock:${PROJECT}`;
const PROJECT_HASH = `#/settings/threads?project=${PROJECT_GROUP}&checkout=${PROJECT}`;

/** The CSS with its comments stripped, so a rule match cannot land inside one. */
function stylesheet(path: string): string {
  return readFileSync(join(process.cwd(), path), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
}

/** No inline width or min-width asks a narrow window for room it does not have. */
function expectNoInlineWidthPast(root: HTMLElement, width: number) {
  for (const element of root.querySelectorAll<HTMLElement>("[style]")) {
    for (const property of ["width", "minWidth"] as const) {
      const value = element.style[property];
      const pixels = /^(\d+(?:\.\d+)?)px$/.exec(value);
      if (pixels) expect(Number(pixels[1]), `${property}: ${value} in a ${width} px window`).toBeLessThanOrEqual(width);
    }
  }
}

/** The body of the first block with this header that names `selector`, braces balanced. */
function narrowBlock(css: string, header: string, selector: string): string {
  let from = 0;
  while (from < css.length) {
    const at = css.indexOf(header, from);
    if (at < 0) break;
    const open = css.indexOf("{", at);
    if (open < 0) break;
    let depth = 0;
    let end = open;
    for (; end < css.length; end++) {
      if (css[end] === "{") depth++;
      else if (css[end] === "}") {
        depth--;
        if (depth === 0) break;
      }
    }
    const body = css.slice(open + 1, end);
    if (body.includes(selector)) return body;
    from = end + 1;
  }
  throw new Error(`No ${header} block names ${selector}`);
}

/** The project's own map makes the per-engine trigger carry the "Set for this project" layer icon. */
function storeProjectChoice(map: Record<string, string>) {
  mock.handle("PUT", `/api/projects/${PROJECT}/preferences`, { values: { text_generation_models: map } });
}

/** Opens a row's model menu and proves its choices survived the narrow width. */
async function openModelMenu(row: HTMLElement) {
  const user = userEvent.setup();
  const trigger = within(row).getByRole("button", { name: /Automatic|GPT-5\.2 Codex Max/ });
  await user.click(trigger);
  const menu = await screen.findByRole("menu", { name: "Text generator model" });
  expect(within(menu).getByRole("menuitem", { name: "Automatic" })).toBeEnabled();
  expect(within(menu).getByRole("menuitem", { name: "GPT-5.2 Codex" })).toBeEnabled();
  await user.keyboard("{Escape}");
}

beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
});

afterEach(() => {
  setEngineHostApi(null);
});

describe("textgen-narrow", () => {
  it.each([320, 520, 640])("keeps every engine's model menu reachable at %i px", async (width) => {
    setViewportWidth(width);
    const { container } = render(<div className="settings-page"><TextGenerators /></div>);

    // Wait for the list, not the heading: the heading is drawn before the read answers.
    await screen.findByText("Claude Code");
    expect(screen.getByRole("heading", { name: "Text generators" })).toBeVisible();
    for (const name of ["Claude Code", "Codex", "OpenCode"]) {
      const row = screen.getByText(name).closest(".setting-line") as HTMLElement;
      expect(row.querySelector(".setting-line-control")).not.toBeNull();
      expect(within(row).getByRole("button", { name: /Automatic|No models listed/ })).toBeVisible();
    }
    const codexRow = screen.getByText("Codex").closest(".setting-line") as HTMLElement;
    await openModelMenu(codexRow);
    expect(screen.getByText(/Generates thread titles and commit\/PR text\./)).toBeVisible();
    expectNoInlineWidthPast(container, width);
  });

  it("wraps the row under the settings pane rule, and still declares the 560 px cap", () => {
    const css = stylesheet("src/features/settings/pages/textGenerators.css");
    const narrow = narrowBlock(css, "@media (max-width: 560px)", ".text-generators .setting-line");
    expect(narrow).toMatch(/\.text-generators \.setting-line\s*\{[^}]*flex-wrap: nowrap;[^}]*align-items: flex-start;/s);
    expect(narrow).toMatch(/\.text-generators \.setting-line-text\s*\{[^}]*flex: 1 1 0;[^}]*min-width: 0;/s);
    expect(narrow).toMatch(/\.text-generators \.setting-line-control\s*\{[^}]*flex: 0 1 auto;[^}]*max-width: 48%;/s);
    expect(narrow).toMatch(/\.text-generators \.textgen-trigger\s*\{[^}]*max-width: 100%;/s);
    // Long model names wrap instead of pushing the row sideways.
    expect(narrow).toMatch(/\.text-generators \.setting-line-title,\s*\.text-generators \.setting-line-desc\s*\{[^}]*overflow-wrap: anywhere;/s);
    // The base settings row, which outranks the 560 px cap, is what actually drops the control under the text in a
    // narrow pane; its 180 px label basis is why the control cannot stay beside it.
    const settings = stylesheet("src/features/settings/settingsDesign.css");
    expect(settings).toMatch(/\.settings-page \.setting-line:not\(\.setting-line-stacked\)\s*\{[^}]*flex-wrap: wrap;[^}]*row-gap: 8px;/s);
    expect(settings).toMatch(/\.settings-page \.setting-line:not\(\.setting-line-stacked\) > \.setting-line-text\s*\{[^}]*flex-basis: 180px;/s);
    expect(settings).toMatch(/\.settings-page \.setting-line:not\(\.setting-line-stacked\) > \.setting-line-control\s*\{[^}]*max-width: 100%;/s);
  });
});

describe("textgen-project-own-narrow", () => {
  it.each([320, 520, 640])("keeps the project's own choice and model menu reachable at %i px", async (width) => {
    setViewportWidth(width);
    storeProjectChoice({ codex: "gpt-5.2-codex-max" });
    window.location.hash = PROJECT_HASH;
    const { container } = render(
      <div className="settings-page">
        <SettingsScopeProvider section="threads">
          <TextGenerators />
        </SettingsScopeProvider>
      </div>,
    );

    await screen.findByText("Codex");
    const codexRow = screen.getByText("Codex").closest(".setting-line") as HTMLElement;
    expect(within(codexRow).getByLabelText("Set for this project")).toBeVisible();
    expect(within(codexRow).getByRole("button", { name: "GPT-5.2 Codex Max" })).toBeVisible();
    await openModelMenu(codexRow);
    expectNoInlineWidthPast(container, width);
  });

  it("uses the settings pane's wrapping row for a project's inherited trigger", () => {
    const css = stylesheet("src/features/settings/pages/textGenerators.css");
    expect(css).toMatch(/\.textgen-trigger\s*\{[^}]*min-width: 0;[^}]*max-width: 240px;/s);
    const narrow = narrowBlock(css, "@media (max-width: 560px)", ".text-generators .textgen-trigger");
    expect(narrow).toMatch(/\.text-generators \.textgen-trigger\s*\{[^}]*max-width: 100%;/);
    const settings = stylesheet("src/features/settings/settingsDesign.css");
    expect(settings).toMatch(/\.settings-page \.setting-line:not\(\.setting-line-stacked\) > \.setting-line-control\s*\{[^}]*max-width: 100%;/s);
  });
});

describe("update-tracks-narrow", () => {
  it.each([320, 520, 640])("keeps Stable current and Nightly disabled without Planned pill at %i px", async (width) => {
    setViewportWidth(width);
    const { container } = render(<SettingsPage section="maintenance" onClose={() => undefined} />);

    // The settings shell is the frame's narrow change: the search field and section list move above the page.
    expect(container.querySelector(".settings-page")).not.toBeNull();
    expect(container.querySelector(".settings-side")).not.toBeNull();
    expect(container.querySelector(".settings-main")).not.toBeNull();
    const tracks = await screen.findByRole("radiogroup", { name: "Update track" });
    const stable = within(tracks).getByRole("radio", { name: /Stable/ });
    expect(stable).toBeChecked();
    expect(within(stable).getByText("Current")).toBeVisible();
    expect(within(tracks).getByText("Tested releases. Recommended.")).toBeVisible();
    const nightly = within(tracks).getByRole("radio", { name: /Nightly/ });
    expect(nightly).not.toBeChecked();
    expect(nightly).toHaveAttribute("aria-disabled", "true");
    expect(within(nightly).queryByText("Planned")).toBeNull();
    expect(within(nightly).getByText("A build every night. Newer, and sometimes broken.")).toBeVisible();
    expectNoInlineWidthPast(container, width);
  });

  it("stacks the settings shell at <= 640 px and keeps the track rows one line with wrapping text", () => {
    const pages = stylesheet("src/styles/pages.css");
    const shell = narrowBlock(pages, "@media (max-width: 640px)", ".settings-page");
    expect(shell).toMatch(/\.settings-page\s*\{[^}]*grid-template-columns: minmax\(0, 1fr\);[^}]*grid-template-rows: auto minmax\(0, 1fr\);/);
    expect(shell).toMatch(/\.settings-side\s*\{[^}]*max-height: 140px;[^}]*border-bottom: 1px solid var\(--color-border\);/);
    expect(shell).toMatch(/\.settings-group\s*\{\s*display: none;/);
    expect(shell).toMatch(/\.settings-nav\s*\{[^}]*flex-direction: row;[^}]*overflow-x: auto;/);
    // The update track itself is the same as the wide frame: two stacked cards, text wrapping inside its column.
    const design = stylesheet("src/features/settings/settingsDesign.css");
    expect(design).toMatch(/\.set-tracks\s*\{[^}]*flex-direction: column;/s);
    expect(design).toMatch(/\.set-track\s*\{[^}]*display: flex;[^}]*align-items: flex-start;/s);
    expect(design).toMatch(/\.set-track small\s*\{[^}]*display: block;[^}]*line-height: 1.45;/s);
  });
});

describe("updater-signed-refused-narrow", () => {
  it.each([320, 520, 640])("keeps the refused download's banner and Retry download reachable at %i px", async (width) => {
    setViewportWidth(width);
    const app = { current: "0.42.1", latest: "0.43.0", notes: null, mode: "desktop", can_apply: true, blocked_reason: null, unconfigured: false,
      phase: "available", release_id: "release-1", operation: 1, update_error: "The update signature could not be verified.",
      failed_phase: "downloading", failed_version: "0.43.0" };
    mock.patchUpdates({ app: app as unknown as AppUpdateStatus });
    await useWorkspace.getState().refreshUpdates();
    const { container } = render(<SettingsPage section="maintenance" onClose={() => undefined} />);

    expect(container.querySelector(".settings-page")).not.toBeNull();
    expect(await screen.findByText("Couldn’t download 0.43.0. Try again.")).toBeVisible();
    expect(screen.getByText("0.42.1 · 0.43.0 is available")).toBeVisible();
    expect(screen.getByRole("button", { name: "Retry download" })).toBeVisible();
    expectNoInlineWidthPast(container, width);
  });
});

const SECRETS_FORMATS = [
  ["Private key block", "-----BEGIN … PRIVATE KEY-----"],
  ["API key", "sk-••••••••"],
  ["GitHub token", "ghp_••••••••"],
  ["AWS access key", "AKIA••••••••"],
  ["AWS secret key", "40 characters after an access key"],
  ["Slack token", "xoxb-••••••••"],
  ["Bearer token", "Bearer ••••••••"],
  ["JSON Web Token", "eyJ•••••.•••••.•••••"],
  ["Environment values named like a secret", "KEY, TOKEN, SECRET, PASSWORD"],
] as const;

describe("redact-settings-narrow", () => {
  it.each([320, 520, 640])("redact-settings-narrow: keeps every Secrets row, switch and Manage reachable at %i px", async (width) => {
    setViewportWidth(width);
    const { container } = render(<SettingsPage section="secrets" onClose={() => undefined} />);

    await screen.findByText("Where values are hidden");
    expect(screen.getByRole("searchbox", { name: "Search settings" })).toHaveAttribute("placeholder", "Search settings");
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByRole("link", { name: "Secrets" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("heading", { level: 1, name: "Secrets" })).toBeInTheDocument();
    expect(container.querySelector(".settings-title")).toHaveTextContent("Secrets");
    expect(screen.getByText(/Hides secret-like values in the Crew ledger, Crew objects, terminal blocks/)).toBeVisible();

    expect(screen.getByRole("heading", { name: "Where values are hidden" })).toBeVisible();
    expect(screen.getByText("Terminal blocks", { selector: ".setting-line-title" })).toBeVisible();
    expect(screen.getByText("Replaced by a grey mask.")).toBeVisible();
    expect(screen.getByRole("switch", { name: "Terminal blocks" })).toBeChecked();

    const agentsRow = screen.getByText("What agents read", { selector: ".setting-line-title" }).closest(".setting-line") as HTMLElement;
    expect(within(agentsRow).getByText(/On by default per project\./)).toBeVisible();
    expect(within(agentsRow).queryByRole("switch")).toBeNull();
    expect(within(agentsRow).queryByRole("button")).toBeNull();

    expect(screen.getByText("Crew ledger and Crew objects", { selector: ".setting-line-title" })).toBeVisible();
    expect(screen.getByText(/Locked on for all projects\./)).toBeVisible();
    expect(screen.getByText("On, locked")).toBeVisible();
    expect(screen.queryByRole("switch", { name: /Crew ledger/ })).toBeNull();

    expect(screen.getByText("Projects with redaction off", { selector: ".setting-line-title" })).toBeVisible();
    expect(screen.getByText("None. Redaction is on in every project.")).toBeVisible();
    const manage = screen.getAllByRole("button", { name: "Manage" });
    expect(manage).toHaveLength(1);
    expect(manage[0]).toBeVisible();

    expect(screen.getByRole("heading", { name: "Recognised formats" })).toBeVisible();
    expect(screen.getByText("They apply to terminal blocks and to what agents read. Crew uses every format whatever is set here.")).toBeVisible();
    for (const [label, example] of SECRETS_FORMATS) {
      expect(screen.getByText(label, { selector: ".setting-line-title" })).toBeVisible();
      expect(screen.getByText(example)).toBeVisible();
      expect(screen.getByRole("switch", { name: label })).toBeChecked();
    }

    expect(screen.getByRole("heading", { name: "Your patterns" })).toBeVisible();
    expect(screen.getByText("Applies to Crew ledger reads (including old rows), agent inputs, and terminal blocks.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Add pattern" })).toBeVisible();
    expect(screen.queryByText(/not applied yet/i)).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expectNoInlineWidthPast(container, width);
  });

  it("redact-settings-narrow: stacks the settings shell at <= 640 px and declares single-line ellipsis on switch descriptions", () => {
    const pages = stylesheet("src/styles/pages.css");
    const shell = narrowBlock(pages, "@media (max-width: 640px)", ".settings-page");
    expect(shell).toMatch(/\.settings-page\s*\{[^}]*grid-template-columns: minmax\(0, 1fr\);[^}]*grid-template-rows: auto minmax\(0, 1fr\);/);
    expect(shell).toMatch(/\.settings-group\s*\{\s*display: none;/);
    expect(shell).toMatch(/\.settings-nav\s*\{[^}]*flex-direction: row;[^}]*overflow-x: auto;/);
    expect(shell).toMatch(/\.settings-head\s*\{\s*padding: 12px 16px 4px;/);
    expect(shell).toMatch(/\.settings-body\s*\{\s*padding: 6px 16px 32px;/);

    const secrets = stylesheet("src/features/settings/secrets/Secrets.css");
    expect(secrets).toMatch(
      /\.settings-page \.setting-line-desc:has\(\+ \.setting-line-control input\[role="switch"\]\)\s*\{[^}]*overflow: hidden;\s*text-overflow: ellipsis;\s*white-space: nowrap;\s*max-width: 100%;/s,
    );
  });

  it("keeps the desktop sidebar from 641 px and aligns the compact header at <= 640 px", () => {
    setViewportWidth(641);
    expect(window.matchMedia("(max-width: 640px)").matches).toBe(false);
    setViewportWidth(640);
    expect(window.matchMedia("(max-width: 640px)").matches).toBe(true);
    setViewportWidth(600);
    expect(window.matchMedia("(max-width: 640px)").matches).toBe(true);
    const design = stylesheet("src/features/settings/settingsDesign.css");
    const header = design.includes("@media (max-width: 640px)") ? "@media (max-width: 640px)" : "@media (max-width: 599px)";
    const narrowCrumbs = narrowBlock(design, header, ".settings-crumbs");
    expect(narrowCrumbs).toMatch(/\.settings-crumbs\s*\{\s*padding: 12px 16px 0;/);
  });
});

describe("providers-narrow", () => {
  it.each([320, 520, 640])("keeps Providers table rows, EngineHost and KeyStorage reachable with zero horizontal overflow at %i px", async (width) => {
    const user = userEvent.setup();
    setViewportWidth(width);
    setEngineHostApi(createEngineHostMock());
    await useWorkspace.getState().refreshEngines();
    const { container } = render(<SettingsPage section="providers" onClose={() => undefined} />);

    const provTable = await screen.findByRole("table", { name: "Providers" });
    expect(provTable).toHaveClass("set-tbl", "prov");
    const main = container.querySelector(".settings-main") as HTMLElement;
    await user.click(await within(main).findByRole("button", { name: /^Advanced/ }));
    expect(await screen.findByRole("table", { name: "Engine host" })).toBeVisible();
    expect(await screen.findByRole("table", { name: "API key storage" })).toBeVisible();

    const claudeRow = within(provTable).getByText("Claude", { selector: ".name" }).closest("[role=row]") as HTMLElement;
    expect(within(claudeRow).getAllByRole("cell")).toHaveLength(6);
    expect(within(claudeRow).getByRole("switch", { name: "Use Claude" })).toBeVisible();

    expectNoInlineWidthPast(container, width);
    expect(provTable.scrollWidth).toBeLessThanOrEqual(provTable.clientWidth);
  });

  it("stacks the Providers table into cards below 560 px (including 528 px down to 320 px)", () => {
    const css = stylesheet("src/features/settings/settingsDesign.css");
    const cards = narrowBlock(css, "@container (max-width: 559px)", ".set-tbl.prov .set-tr");
    expect(cards).toMatch(/\.set-tbl\.prov \.set-tr\s*\{[^}]*grid-template-columns: 28px minmax\(0, 1fr\) fit-content\(48%\);/s);
    expect(cards).toMatch(/\.set-tbl\.prov \.set-tr\.h\s*\{\s*display: none;/);
    expect(cards).toMatch(/\.set-tbl\.prov \.set-tr > :nth-child\(2\) > :first-child\s*\{[^}]*grid-column: 2;\s*grid-row: 1;/s);
    expect(cards).toMatch(/\.set-tbl\.prov \.set-tr > :nth-child\(4\)\s*\{[^}]*grid-column: 3;\s*grid-row: 1;/s);
    expect(cards).toMatch(/\.set-tbl\.prov \.set-tr > :nth-child\(3\)\s*\{[^}]*display: block;\s*grid-column: 1 \/ -1;[^}]*white-space: normal;\s*overflow-wrap: anywhere;/s);
    expect(cards).toMatch(/\.set-tbl\.prov \.set-tr > :nth-child\(2\) > \.sub\s*\{[^}]*grid-column: 1 \/ -1;[^}]*white-space: normal;\s*overflow-wrap: anywhere;/s);
    expect(cards).toMatch(/\.set-tbl\.prov \.set-tr > :nth-child\(5\)\s*\{[^}]*grid-column: 1 \/ 3;\s*order: 3;/s);
    expect(cards).toMatch(/\.set-tbl\.prov \.set-tr > :nth-child\(6\)\s*\{[^}]*grid-column: 3;\s*order: 3;/s);
  });
});

describe("enginehost-keychain-list-narrow", () => {
  it.each([320, 520])("keeps EngineHost, KeyStorage, ACP registry and Source Control Hosts rows reachable without overflow at %i px", async (width) => {
    const user = userEvent.setup();
    setViewportWidth(width);
    setEngineHostApi(createEngineHostMock());
    await useWorkspace.getState().refreshEngines();
    const providers = render(<SettingsPage section="providers" onClose={() => undefined} />);
    const main = providers.container.querySelector(".settings-main") as HTMLElement;
    await user.click(await within(main).findByRole("button", { name: /^Advanced/ }));
    const hostTable = await screen.findByRole("table", { name: "Engine host" });
    const keyTable = await screen.findByRole("table", { name: "API key storage" });
    expect(within(keyTable).getByText("Cursor", { selector: ".name" })).toBeVisible();
    expect(within(keyTable).getByRole("button", { name: "Replace…" })).toBeVisible();
    expect(within(hostTable).getByRole("button", { name: "Try again" })).toBeVisible();
    expectNoInlineWidthPast(providers.container, width);
    expect(hostTable.scrollWidth).toBeLessThanOrEqual(hostTable.clientWidth);
    expect(keyTable.scrollWidth).toBeLessThanOrEqual(keyTable.clientWidth);

    await user.click(screen.getByRole("button", { name: "Browse" }));
    const acpTable = await screen.findByRole("table", { name: "ACP registry" });
    expect(acpTable).toHaveClass("set-tbl", "eh-table");
    for (const row of within(acpTable).getAllByRole("row")) {
      expect(row.style.gridTemplateColumns).toBe("");
    }
    expect(within(acpTable).getByText("Not available", { selector: ".set-pill" })).toBeVisible();
    expect(within(acpTable).getByText("Can't be installed here")).toBeVisible();
    expectNoInlineWidthPast(providers.container, width);
    expect(acpTable.scrollWidth).toBeLessThanOrEqual(acpTable.clientWidth);
    providers.unmount();

    const sourceControl = render(<SettingsPage section="source-control" onClose={() => undefined} />);
    const hostsTable = await screen.findByRole("table", { name: "Hosts" });
    expect(hostsTable).toHaveClass("set-tbl", "set-hosts");
    expect(within(hostsTable).getByText("GitHub", { selector: ".name" })).toBeVisible();
    expectNoInlineWidthPast(sourceControl.container, width);
    expect(hostsTable.scrollWidth).toBeLessThanOrEqual(hostsTable.clientWidth);
  });

  it("stacks EngineHost/ACP registry rows and .set-host rows via container queries with wrapping pills and actions", () => {
    const engineHostCss = stylesheet("src/features/settings/engineHost/engineHost.css");
    expect(engineHostCss).toMatch(/\.eh-table\s*\{\s*container-type: inline-size;/);
    expect(engineHostCss).toMatch(/\.eh-table \.name,\s*\.eh-table \.sub\s*\{\s*overflow-wrap: anywhere;/s);
    const ehNarrow = narrowBlock(engineHostCss, "@container (max-width: 419px)", ".eh-table .set-tr");
    expect(ehNarrow).toMatch(/\.eh-table \.set-tr\s*\{[^}]*grid-template-columns: 28px minmax\(0, 1fr\);/s);
    expect(ehNarrow).toMatch(/\.eh-table \.set-tr > :nth-child\(2\)\s*\{\s*min-width: 0;/);
    expect(ehNarrow).toMatch(/\.eh-table \.set-tr > :nth-child\(3\)\s*\{[^}]*grid-column: 2;/s);
    expect(ehNarrow).toMatch(/\.eh-table \.set-tr > :nth-child\(4\)\s*\{[^}]*grid-column: 2;/s);
    expect(ehNarrow).toMatch(/\.eh-table \.set-pill\s*\{[^}]*max-width: 100%;[^}]*height: auto;[^}]*overflow-wrap: anywhere;\s*white-space: normal;/s);
    expect(ehNarrow).toMatch(/\.eh-table \.set-tr \.row-actions\s*\{[^}]*flex-wrap: wrap;[^}]*max-width: 100%;/s);

    const hostRowsCss = stylesheet("src/features/settings/sections/hostRows.css");
    expect(hostRowsCss).not.toMatch(/@media/);
    expect(hostRowsCss).toMatch(/\.set-hosts\s*\{\s*container-type: inline-size;/);
    expect(hostRowsCss).toMatch(/\.set-hosts \.set-host\s*\{[^}]*grid-template-columns: 28px minmax\(0, 1fr\) 150px 200px;/s);
    const hostCompact = narrowBlock(hostRowsCss, "@container (max-width: 599px)", ".set-hosts .set-host");
    expect(hostCompact).toMatch(/\.set-hosts \.set-host\s*\{[^}]*grid-template-columns: 28px minmax\(0, 1fr\) minmax\(0, 96px\) minmax\(0, 88px\);\s*gap: 8px;/s);
    expect(hostCompact).toMatch(/\.set-hosts \.set-host > :nth-child\(3\)\s*\{\s*min-width: 0;/);
    expect(hostCompact).toMatch(/\.set-hosts \.set-host \.set-pill\s*\{[^}]*max-width: 100%;[^}]*height: auto;[^}]*overflow-wrap: anywhere;\s*white-space: normal;/s);
    const hostNarrow = narrowBlock(hostRowsCss, "@container (max-width: 419px)", ".set-hosts .set-host");
    expect(hostNarrow).toMatch(/\.set-hosts \.set-host\s*\{[^}]*grid-template-columns: 28px minmax\(0, 1fr\);[^}]*align-items: start;[^}]*gap: 8px 12px;[^}]*padding-block: 10px;/s);
    expect(hostNarrow).toMatch(/\.set-hosts \.set-host > :nth-child\(2\)\s*\{\s*min-width: 0;/);
    expect(hostNarrow).toMatch(/\.set-hosts \.set-host > :nth-child\(3\)\s*\{[^}]*grid-column: 2;/s);
    expect(hostNarrow).toMatch(/\.set-hosts \.set-host > :nth-child\(4\)\s*\{[^}]*grid-column: 2;/s);
  });
});

describe("engine-new-list-narrow", () => {
  it.each([560, 320])("renders Providers and ACP registry cleanly without Planned or overflow at %i px", async (width) => {
    const user = userEvent.setup();
    setViewportWidth(width);
    await useWorkspace.getState().refreshEngines();
    const { container } = render(<SettingsPage section="providers" onClose={() => undefined} />);

    expect(screen.queryByRole("button", { name: "Add engine" })).toBeNull();
    await user.click(await screen.findByRole("button", { name: "Add provider" }));
    expect(await screen.findByRole("heading", { name: "Add provider" })).toBeVisible();

    const table = await screen.findByRole("table", { name: "Add provider" });
    expect(table).toHaveClass("set-tbl", "eh-table");
    const providers = await within(table).findByRole("rowgroup", { name: "Providers" });
    const registry = await within(table).findByRole("rowgroup", { name: "ACP registry" });
    expect(within(table).queryByRole("rowgroup", { name: "Not built yet" })).toBeNull();

    const claudeRow = within(providers).getByText("Claude Code", { selector: ".name" }).closest("[role=row]") as HTMLElement;
    expect(within(claudeRow).getByText("Found", { selector: ".set-pill" })).toBeVisible();
    expect(within(claudeRow).getByRole("button", { name: "Open" })).toBeVisible();

    const gooseRow = within(registry).getByText("Goose", { selector: ".name" }).closest("[role=row]") as HTMLElement;
    expect(within(gooseRow).getByText("Not found", { selector: ".set-pill" })).toBeVisible();
    expect(within(gooseRow).getByText("Binary", { selector: ".set-pill" })).toBeVisible();
    expect(within(gooseRow).getByRole("button", { name: "Install Goose" })).toBeVisible();

    const legacyRow = within(registry).getByText("Legacy Agent", { selector: ".name" }).closest("[role=row]") as HTMLElement;
    expect(within(legacyRow).getByText("Not available", { selector: ".set-pill" })).toBeVisible();
    expect(within(legacyRow).getByText("Can’t be installed here")).toBeVisible();

    for (const name of ["Pi", "Muse"]) {
      const row = within(providers).getByText(name, { selector: ".name" }).closest("[role=row]") as HTMLElement;
      expect(within(row).getByText("Not installed", { selector: ".set-pill" })).toBeVisible();
    }
    expect(within(table).queryByText("Planned")).toBeNull();
    expect(within(table).queryByText("Not built yet")).toBeNull();

    for (const row of within(table).getAllByRole("row")) {
      expect(row.style.gridTemplateColumns).toBe("");
    }
    expectNoInlineWidthPast(container, width);
    expect(table.scrollWidth).toBeLessThanOrEqual(table.clientWidth);
  });

  it("preserves single-row alignment above 419 px (560 px viewport) and stacks rows at <= 419 px", () => {
    setViewportWidth(560);
    expect(window.matchMedia("(max-width: 599px)").matches).toBe(true);

    const engineHostCss = stylesheet("src/features/settings/engineHost/engineHost.css");
    expect(engineHostCss).toMatch(/\.eh-table\s*\{\s*container-type: inline-size;/);
    expect(engineHostCss).toMatch(/\.eh-table \.set-tr\s*\{[^}]*grid-template-columns: 28px minmax\(0, 1fr\) auto auto;/s);
    expect(engineHostCss).toMatch(/\.eh-table \.name,\s*\.eh-table \.sub\s*\{\s*overflow-wrap: anywhere;/s);
    expect(engineHostCss).toMatch(/\.eh-chips\s*\{[^}]*flex-wrap:\s*wrap;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
    expect(engineHostCss).toMatch(/\.eh-table \.row-actions\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
    expect(engineHostCss).toMatch(/\.eh-table \.row-actions button\s*\{[^}]*flex:\s*none;[^}]*white-space:\s*nowrap;/s);

    const ehNarrow = narrowBlock(engineHostCss, "@container (max-width: 419px)", ".eh-table .set-tr");
    expect(ehNarrow).toMatch(/\.eh-table \.set-tr\s*\{[^}]*grid-template-columns: 28px minmax\(0, 1fr\);/s);
    expect(ehNarrow).toMatch(/\.eh-table \.set-tr > :nth-child\(3\)\s*\{[^}]*grid-column: 2;/s);
    expect(ehNarrow).toMatch(/\.eh-table \.set-tr > :nth-child\(4\)\s*\{[^}]*grid-column: 2;/s);
    expect(ehNarrow).toMatch(/\.eh-table \.set-tr > :nth-child\(4\):empty\s*\{\s*display: none;/s);
    expect(ehNarrow).toMatch(/\.eh-table \.set-tr \.row-actions button\s*\{[^}]*max-width: 100%;[^}]*white-space: normal;/s);
  });
});
