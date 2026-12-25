import { expect, type Page } from "@playwright/test";
import { chmodSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { openPanelTab } from "../service";

const FIXTURE = resolve(import.meta.dirname, "../../../../crates/orbynd/tests/fixtures/devices-fake-tool.js");

/** Every call the fake device tool fixture recorded, oldest first. */
export interface ToolCall {
  tool: string;
  args: string[];
}

/** Writes an executable shim in `bin` delegating `tool` to the shared fake-tool fixture with `stateDir`. */
export function writeFakeDeviceTool(bin: string, stateDir: string, tool: string): void {
  const path = join(bin, tool);
  if (process.platform === "win32") {
    const node = process.execPath.replace(/%/g, "%%");
    const fixture = FIXTURE.replace(/%/g, "%%");
    const dir = stateDir.replace(/%/g, "%%");
    writeFileSync(`${path}.cmd`, `@echo off\r\n"${node}" "${fixture}" ${tool} "${dir}" %*\r\n`);
    return;
  }
  writeFileSync(path, `#!/bin/sh\nexec "${process.execPath}" "${FIXTURE}" ${tool} "${stateDir}" "$@"\n`);
  chmodSync(path, 0o755);
}

/** Reads all recorded calls from `calls.ndjson` in `stateDir`, skipping any half-written trailing line. */
export function readDeviceToolCalls(stateDir: string): ToolCall[] {
  const path = join(stateDir, "calls.ndjson");
  if (!existsSync(path)) return [];
  return readFileSync(path, "utf8")
    .split("\n")
    .filter(Boolean)
    .flatMap((line) => {
      // A fixture can be appending the next line while the test reads; an incomplete line is simply retried.
      try {
        return [JSON.parse(line) as ToolCall];
      } catch {
        return [];
      }
    });
}

/** Opens the thread's Devices side-panel tab with stand-in frame sizing so broken-PNG test frames keep a box. */
export async function openDevicesPanel(page: Page, servicePage: string, threadId: string) {
  await page.goto(`${servicePage}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  await page.addStyleTag({
    content: ".dev-live{width:162px!important;height:360px!important}.dev-live-shot{width:100%!important;height:100%!important}",
  });
  return openPanelTab(page, "Devices");
}
