import { readFileSync } from "node:fs";
import { join } from "node:path";
import { configure, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import "../../../app/routeScreens.test-support";
import { App } from "../../../app/App";
import type { ExplorerFileAction } from "../../../generated/ExplorerFileAction";
import type { ExplorerEntry } from "../../../generated/ExplorerEntry";
import type { ExplorerTree } from "../../../generated/ExplorerTree";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { useExplorer } from "./store";

vi.setConfig({ testTimeout: 30_000 });
configure({ asyncUtilTimeout: 6000 });

const named = (name: string | RegExp) => (typeof name === "string" ? new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`) : name);
const findRow = (name: string | RegExp) => screen.findByRole("treeitem", { name: named(name) });
const sidebar = () => screen.getByRole("navigation", { name: "Workspace" });

const LONG = "a-very-long-file-name-that-cannot-fit-in-a-narrow-explorer.ts";
const REFUSAL = "A folder cannot move inside itself, and this folder is too large to move here.";

const entry = (name: string, path: string, kind: ExplorerEntry["kind"] = "file"): ExplorerEntry => ({
  name,
  path,
  kind,
  size: kind === "directory" ? null : 10,
  ignored: false,
  change: null,
  has_changes: false,
});

const sorted = (entries: readonly ExplorerEntry[]): ExplorerEntry[] =>
  [...entries].sort((a, b) => (a.kind === b.kind ? a.name.localeCompare(b.name) : a.kind === "directory" ? -1 : 1));

function serveOps(options: { onWrite?: (action: ExplorerFileAction) => Response | undefined; tree?: (path: string, tree: ExplorerTree) => ExplorerTree } = {}) {
  const writes: ExplorerFileAction[] = [];
  const real = fetch;
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    if (method === "POST" && url.endsWith("/files/mutate")) {
      const action = JSON.parse(String(init?.body)) as ExplorerFileAction;
      writes.push(action);
      return options.onWrite?.(action) ?? new Response(null, { status: 204 });
    }
    if (method === "GET" && url.includes("/tree?")) {
      const response = await real(input, init);
      if (!response.ok) return response;
      const body = (await response.json()) as ExplorerTree;
      const path = new URL(url, "http://x").searchParams.get("path") ?? "";
      return new Response(JSON.stringify(options.tree?.(path, body) ?? body), { status: 200 });
    }
    return real(input, init);
  }));
  return writes;
}

beforeEach(() => {
  useExplorer.getState().reset();
  installMockFetch();
  useUi.setState({ projectFolders: true, panelOpen: false, panelTab: null, panelTabOrder: ["diff", "browser", "activity", "side", "tools"], panelTabsClosed: ["diff", "browser", "activity", "side", "tools"], layouts: {}, leftBarView: "files", explorerOpen: {}, sidebarWidth: 180 });
  useUi.getState().setPrefs({ welcomeDone: true });
  window.location.hash = "#/threads/t-done";
});

afterEach(() => {
  configure({ asyncUtilTimeout: 1000 });
  vi.restoreAllMocks();
});

it("draws a 180 px explorer's name fields across the row and shows a long name's end", async () => {
  serveOps({
    tree: (path, tree) => (path === "" ? { ...tree, entries: sorted([...tree.entries, entry(LONG, LONG)]) } : tree),
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");

  // New file: the field is one row wide, so a 180 px explorer has no sideways scroll from it.
  await user.click(within(sidebar()).getByRole("button", { name: "New" }));
  await user.click(within(await screen.findByRole("menu", { name: "New" })).getByRole("menuitem", { name: "New file" }));
  const create = await screen.findByRole("textbox", { name: "New file name" });
  const createField = create.closest(".x2field") as HTMLElement;
  expect(createField).toHaveClass("x2field");
  expect(create).toHaveClass("x2field-input");
  // jsdom applies no stylesheet from the feature: the row-wide rules are asserted where they live.
  const css = readFileSync(join(process.cwd(), "src/features/workspace/explorer/fileOps.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  expect(css).toMatch(/\.x2field\s*\{[^}]*width:\s*100%;/s);
  expect(css).toMatch(/\.x2field \.x2field-input\s*\{[^}]*width:\s*100%;/s);
  await user.keyboard("{Escape}");

  // A long rename starts at its end, and typing keeps the end in view.
  const scrollWidth = vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockReturnValue(420);
  const long = await findRow(LONG);
  long.focus();
  await user.keyboard("{F2}");
  const rename = await screen.findByRole("textbox", { name: `Rename ${LONG}` });
  expect(rename.closest(".x2field")).toHaveClass("x2field-in");
  expect(css).toMatch(/\.x2r \.x2field-in\s*\{[^}]*flex:\s*1;[^}]*min-width:\s*0;/s);
  expect(rename.scrollLeft).toBe(420);
  await user.type(rename, "-more");
  expect(rename.scrollLeft).toBe(420);
  expect(scrollWidth).toHaveBeenCalled();
});

it("wraps the service's refusal under a 180 px field without overflowing the explorer", async () => {
  serveOps({
    onWrite: () => new Response(JSON.stringify({ code: "invalid_destination", message: REFUSAL }), { status: 400 }),
    tree: (path, tree) => (path === "" ? { ...tree, entries: sorted([...tree.entries, entry(LONG, LONG)]) } : tree),
  });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("README.md");

  const long = await findRow(LONG);
  long.focus();
  await user.keyboard("{F2}");
  const rename = await screen.findByRole("textbox", { name: `Rename ${LONG}` });
  await user.clear(rename);
  await user.type(rename, "web/redirect.ts");
  await user.keyboard("{Enter}");

  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toBe(REFUSAL);
  expect(alert).toHaveClass("x2field-error");
  // jsdom cannot lay out two lines, so the rules that make the sentence wrap inside a 180 px row are read from the file:
  // it breaks words and stays inside its column, and the row clips sideways rather than growing the tree.
  const css = readFileSync(join(process.cwd(), "src/features/workspace/explorer/fileOps.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  expect(css).toMatch(/\.x2field-error\s*\{[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*anywhere;/s);
  expect(css).toMatch(/\.x2field-error\s*\{[^}]*max-width:\s*100%;/s);
  expect(css).toMatch(/\.x2field\s*\{[^}]*max-width:\s*100%;/s);
  expect(rename.closest(".x2r")).toHaveClass("x2r-edit");
  expect(css).toMatch(/\.x2field-row,\s*\n\.x2r\.x2r-edit\s*\{[^}]*overflow-x:\s*hidden;/s);
});
