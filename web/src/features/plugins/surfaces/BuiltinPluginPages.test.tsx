import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as pluginsApi from "../api";
import { DevicesPluginPage } from "./BuiltinPluginPages";

describe("DevicesPluginPage", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("UX-149: keeps column headers accessible and labels stacked cells on narrow widths", async () => {
    vi.spyOn(pluginsApi, "deviceTools").mockResolvedValue({
      checked_at: "2026-12-27T00:00:00Z",
      tools: [
        { id: "xcrun", name: "Xcode simctl", required: true, state: "ready", version: "16.2", note: "Installed" },
        { id: "adb", name: "Android adb", required: false, state: "missing", note: "Not installed" },
      ],
    });
    render(<DevicesPluginPage />);
    const table = await screen.findByRole("table", { name: "Device tools" });
    expect(within(table).getAllByRole("columnheader").map((el) => el.textContent)).toEqual([
      "Tool",
      "Role",
      "Status",
      "Details",
    ]);
    const dataRows = within(table).getAllByRole("row").slice(1);
    expect(dataRows).toHaveLength(2);
    for (const row of dataRows) {
      expect(within(row).getAllByRole("cell").map((el) => el.getAttribute("data-label"))).toEqual([
        "Tool",
        "Role",
        "Status",
        "Details",
      ]);
    }

    const surfacesCss = readFileSync(join(process.cwd(), "src/features/plugins/ui/plugins-surfaces.css"), "utf8");
    expect(surfacesCss).not.toMatch(/\.plugins-devices-table\s+\.set-tr\.h\s*\{[^}]*display:\s*none/s);
    expect(surfacesCss.match(/\.plugins-devices-table\s+\.set-tr\.h\s*\{[^}]*clip-path:\s*inset\(50%\)/gs)).toHaveLength(2);
    expect(surfacesCss).toMatch(/\.plugins-devices-table\s+\.set-tr\s*>\s*:is\(:nth-child\(1\),\s*:nth-child\(3\)\)\[data-label\]::before/);
    expect(surfacesCss).toMatch(/\.plugins-devices-table\s+\.set-tr\s*>\s*:is\(:nth-child\(2\),\s*:nth-child\(4\)\)\[data-label\]::before/);
  });
});
