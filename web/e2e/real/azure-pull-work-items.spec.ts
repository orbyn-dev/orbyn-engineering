import { expect, test, type Locator } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { startProject } from "./service";

// Only the Azure CLI is simulated. Both the UI and the real service must observe
// the saved relationship, even when the process exits after applying a change.
const azure = String.raw`
const { appendFileSync, existsSync, rmSync, writeFileSync } = require("node:fs");
const { join } = require("node:path");
const args = process.argv.slice(2);
const operation = args.join(" ");
const flag = (name) => args[args.indexOf(name) + 1];
const reply = (value) => { console.log(JSON.stringify(value)); process.exit(0); };
const linked = join(__dirname, "linked");
const repository = {
  id: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee", name: "App",
  project: { id: "11111111-2222-3333-4444-555555555555", name: "Billing" },
};
const pull = {
  pullRequestId: 5, title: "Round invoices", status: "active", repository,
  sourceRefName: "refs/heads/rounding", targetRefName: "refs/heads/main",
  lastMergeSourceCommit: { commitId: "a".repeat(40) }, lastMergeTargetCommit: { commitId: "b".repeat(40) },
  createdBy: { id: "98765432-1111-2222-3333-000000000001", uniqueName: "ada@example.invalid" }, reviewers: [], labels: [],
};
const item = { id: 42, fields: {
  "System.Title": "Invoice rounding " + "x".repeat(80), "System.State": "Ready for QA", "System.TeamProject": "Billing",
} };
if (args[0] === "version") reply({ "azure-cli": "2.94.1", extensions: { "azure-devops": "1.0.12" } });
if (operation.startsWith("account show ")) reply("ada@example.invalid");
if (flag("--organization") !== "https://dev.azure.com/fabrikam" || flag("--detect") !== "false") process.exit(1);
if (flag("--resource") === "repositories") reply(repository);
if (operation.startsWith("repos pr list ")) reply([pull]);
if (operation.startsWith("repos pr show ") && flag("--id") === "5") reply(pull);
if (operation.startsWith("boards work-item show ") && flag("--id") === "42") reply(item);
if (operation.startsWith("repos pr work-item ") && flag("--id") === "5") {
  if (args[3] === "list") reply(existsSync(linked) ? [item] : []);
  if (flag("--work-items") !== "42" || !["add", "remove"].includes(args[3])) process.exit(1);
  appendFileSync(join(__dirname, "writes"), args[3] + "\n");
  if (args[3] === "add") writeFileSync(linked, "42");
  else rmSync(linked);
  if (existsSync(join(__dirname, "disconnect"))) process.exit(1);
  reply(existsSync(linked) ? [item] : []);
}
if (operation.startsWith("devops invoke ") && flag("--http-method") === "GET") reply({ value: [] });
process.exit(1);
`;

function tools(bin: string) {
  mkdirSync(bin, { recursive: true });
  for (const name of ["az", "gh", "glab", "gt", "tea"]) {
    const script = name === "az" ? azure : "process.exit(1);";
    writeFileSync(join(bin, `${name}.cjs`), script);
    if (process.platform === "win32") {
      writeFileSync(join(bin, `${name}.cmd`), `@echo off\r\nnode "%~dp0${name}.cjs" %*\r\n`);
    } else {
      writeFileSync(join(bin, name), `#!/bin/sh\nexec "${process.execPath}" "$(dirname "$0")/${name}.cjs" "$@"\n`, { mode: 0o755 });
    }
  }
}

async function fits(card: Locator) {
  await card.scrollIntoViewIfNeeded();
  await expect(card).toBeInViewport();
  await expect.poll(() => card.evaluate((element) => {
    const rect = element.getBoundingClientRect();
    return rect.left >= 0 && rect.right <= window.innerWidth && element.scrollWidth <= element.clientWidth;
  })).toBe(true);
}

for (const width of [1500, 760]) {
  test(`Azure Boards links through the service at ${width}px`, async ({ page }, info) => {
    test.setTimeout(90_000);
    const bin = info.outputPath("azure-tools");
    tools(bin);
    const { service } = await startProject({ fakeEngines: true, path: [bin] });
    try {
      execFileSync("git", ["remote", "add", "origin", "https://dev.azure.com/fabrikam/Billing/_git/App"], { cwd: service.repo });
      await page.setViewportSize({ width, height: 900 });
      await page.goto(`${service.page}#/pulls`);
      await page.getByRole("option", { name: /Round invoices/ }).click();
      const card = page.getByRole("article", { name: "Round invoices" }).locator(".pull-work-items");
      const toggle = card.getByRole("button", { name: /^Azure Boards/ });
      await expect(toggle).toHaveAttribute("aria-expanded", "false");
      await toggle.focus();
      await page.keyboard.press("Enter");
      await expect(card.getByText("No linked work items.")).toBeVisible();
      const refresh = card.getByRole("button", { name: "Refresh work items" });
      const input = card.getByRole("textbox", { name: "Work item ID" });
      await page.keyboard.press("Tab");
      await expect(refresh).toBeFocused();
      await page.keyboard.press("Tab");
      await expect(input).toBeFocused();
      await input.fill("0");
      const link = card.getByRole("button", { name: "Link", exact: true });
      await expect(link).toBeDisabled();
      await input.fill("42");
      await page.keyboard.press("Enter");
      const item = card.getByRole("link", { name: /^#42 Invoice rounding/ });
      await expect(item).toHaveAttribute("href", "https://dev.azure.com/fabrikam/Billing/_workitems/edit/42");
      await expect(card.getByText("Ready for QA")).toBeVisible();
      await fits(card);
      await input.fill("42");
      await expect(link).toBeDisabled();
      await expect(card.getByText("Already linked.")).toBeVisible();
      await item.focus();
      await page.keyboard.press("Tab");
      const unlink = card.getByRole("button", { name: "Unlink #42" });
      await expect(unlink).toBeFocused();
      await page.keyboard.press("Enter");
      await expect(card.getByText("No linked work items.")).toBeVisible();
      await expect(item).toHaveCount(0);

      writeFileSync(join(bin, "disconnect"), "");
      await input.fill("42");
      await link.click();
      await expect(card.getByRole("alert")).toContainText("Refresh work items before trying again.");
      await expect(link).toHaveCount(0);
      await fits(card);
      await refresh.click();
      await expect(item).toBeVisible();
      await expect(card.getByRole("alert")).toHaveCount(0);
      expect(readFileSync(join(bin, "writes"), "utf8")).toBe("add\nremove\nadd\n");
    } finally {
      await service.stop();
    }
  });
}
