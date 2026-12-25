import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { EngineStatus } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { wire } from "../../../wire.test-support";
import { ProvidersSection } from "./Providers";
import { engineWrites, makeCodexEngine, openProviderTab, reportEngines } from "./workspace/tests/test-support";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
});

const openProvider = (name: string) => openProviderTab(name, "Advanced");
const report = (engines: EngineStatus[]) => reportEngines(mock, engines);

const rangeWarning =
  "This engine version is outside the supported range for this Orbyn release. Use 0.166.0.";
const engine = (overrides: Partial<EngineStatus> = {}): EngineStatus =>
  makeCodexEngine({
    version: "0.160.0",
    support: "below_minimum",
    update_command: "npm install -g @openai/codex@latest",
    manual_hint: "Update Codex with the installer you used, then refresh.",
    ...overrides,
  });

describe("provider compatibility warning", () => {
  it("offers the recommended version through the installer that owns the binary", async () => {
    const user = userEvent.setup();
    await report([engine({
      compatibility: {
        status: "unsupported",
        message: rangeWarning,
        recommended_version: "0.166.0",
        recommended_command: "npm install -g @openai/codex@0.166.0",
      },
    })]);
    render(<ProvidersSection />);
    await openProvider("Codex");

    expect(await screen.findByText(rangeWarning)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Update" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Install 0.166.0" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("npm install -g @openai/codex@0.166.0")).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Install 0.166.0" }));
    await waitFor(() => expect(engineWrites()).toEqual([{ method: "POST", path: "/api/engines/codex/install-recommended" }]));
    // The page reads the engines again, and the warning is gone once the service reports the version it installed.
    await waitFor(() => expect(screen.queryByText(rangeWarning)).toBeNull());
    const calls = wire();
    expect(calls.slice(calls.findIndex((call) => call.path.endsWith("/install-recommended")) + 1)).toContainEqual({ method: "GET", path: "/api/engines" });
    expect(engineWrites().some((call) => call.path.endsWith("/update"))).toBe(false);
  });

  it("keeps manual instructions when no installer can pin the version", async () => {
    await report([engine({
      compatibility: { status: "unsupported", message: rangeWarning, recommended_version: "0.166.0" },
    })]);
    render(<ProvidersSection />);
    await openProvider("Codex");

    expect(await screen.findByText(rangeWarning)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Install 0.166.0" })).toBeNull();
    expect(
      screen.getByText("Install 0.166.0 with the installer that owns this engine. Update Codex with the installer you used, then refresh."),
    ).toBeVisible();
    // The installer it did prove is still offered.
    expect(screen.getByRole("button", { name: "Update" })).toBeVisible();
  });

  it("says nothing about a version the signed manifest does not flag", async () => {
    await report([engine({ version: "0.166.0", support: "tested", latest: "0.170.0" })]);
    render(<ProvidersSection />);
    await openProvider("Codex");

    expect(await screen.findByRole("button", { name: "Update to 0.170.0" })).toBeVisible();
    expect(screen.queryByText(rangeWarning)).toBeNull();
  });
});
