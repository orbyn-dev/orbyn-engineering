// @vitest-environment node
import { readFileSync } from "node:fs";
import { expect, it } from "vitest";

const css = readFileSync("src/features/repos/repos.css", "utf8");

it("puts a Repos popover row's remove button on its first line, after the counts", () => {
  expect(css).toMatch(/\.repos-pop-row \{[^}]*grid-template-columns: minmax\(0, 1fr\) auto auto;/);
  expect(css).toMatch(/\.repos-pop-row > button \{ grid-row: 1; grid-column: 3; \}/);
});

it("clamps the narrow Repos popover to 320 px and truncates names, paths and branches at <= 640 px", () => {
  expect(css).toMatch(/\.repos-task-branch \{[^}]*display: flex; align-items: center; gap: 4px; min-width: 0;/);
  expect(css).toMatch(/\.repos-task-branch-label \{[^}]*flex: none;/);
  const narrow = /@media \(max-width: 640px\) \{([\s\S]*?)\n\}/.exec(css)?.[1] ?? "";
  expect(narrow).toMatch(/\.pulls-pop:not\(\.pulls-sheet\):has\(> \.repos-pop\) \{[^}]*width:\s*min\(320px,\s*calc\(100vw - 24px\)\) !important;[^}]*max-width:\s*320px;/);
  expect(narrow).toMatch(/\.repos-pop \.repos-name,\s*\.repos-pop \.repos-path,\s*\.repos-pop \.repos-branch \{[^}]*white-space:\s*nowrap;[^}]*overflow:\s*hidden;[^}]*text-overflow:\s*ellipsis;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/);
  expect(narrow).toMatch(/\.repos-pop \.repos-branch \{[^}]*display:\s*block;/);
});

it("keeps ScanDialog body scrollable, styles .mono, and raises .native-status-pill.repos-pill-ok specificity", () => {
  expect(css).toMatch(/\.dialog\.repos-scan \.dialog-body \{[^}]*overflow: auto;[^}]*min-height: 0;/);
  expect(css).toMatch(/\.repos-scan \.mono[^{]*\{[^}]*font-family: var\(--font-mono\);/);
  expect(css).toMatch(/\.native-status-pill\.repos-pill-ok \{[^}]*background: var\(--color-greenSoft\);[^}]*color: var\(--color-green\);/);
});
