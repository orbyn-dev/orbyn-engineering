import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { useConnection } from "../../../../product/state/connection";
import { SettingsPage } from "../../../settings/SettingsPage";
import { installMockFetch } from "../../../../test-support";
import { oracleApi } from "../api";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false, crewPreview: true });
  window.location.hash = "";
});
afterEach(() => {
  window.location.hash = "";
});

const oracleWrites = () =>
  vi.mocked(fetch).mock.calls.filter(([url, init]) => (init?.method ?? "GET") !== "GET" && String(url).includes("/api/crew/oracle"));

describe("Independent oracle live settings and report (#2745)", () => {
  it("opens read-only at Off by default and saves opt-in settings only when Save is clicked", async () => {
    mock.reset("crew-oracle");
    const user = userEvent.setup();
    window.location.hash = "#/settings/crew/oracle";
    render(<SettingsPage section="crew" onClose={() => undefined} />);

    expect(await screen.findByText("Crew › Independent oracle")).toBeVisible();
    expect(await screen.findByText("Off")).toBeVisible();
    expect(oracleWrites()).toHaveLength(0);

    await user.click(screen.getByRole("button", { name: "Configure" }));
    expect(oracleWrites()).toHaveLength(0);

    await user.click(screen.getByRole("switch", { name: "Off" }));
    await user.click(screen.getByRole("radio", { name: "Second distinct engine" }));
    await user.click(screen.getByRole("button", { name: "Author engine" }));
    await user.click(screen.getByRole("option", { name: /^Codex/ }));
    await user.click(screen.getByRole("switch", { name: "Block merge when gating enabled" }));
    await user.click(screen.getByRole("button", { name: "Save" }));

    expect(await screen.findByText("On · Gating")).toBeVisible();
    expect(screen.getByText("Another engine · Codex")).toBeVisible();
    expect(oracleWrites()).toHaveLength(1);
    const [url, init] = oracleWrites()[0] as [string, RequestInit];
    expect(url).toBe("/api/crew/oracle/settings");
    expect(JSON.parse(String(init.body))).toEqual({
      project: "p-app",
      enabled: true,
      runner_kind: "second_engine",
      engine_id: "codex",
      tool_command: null,
      gate_enabled: true,
      rounds: 2,
    });
  });

  it("shows neutral 'Oracle tool not installed' when the configured tool is missing", async () => {
    mock.reset("crew-oracle-missing");
    window.location.hash = "#/settings/crew/oracle";
    render(<SettingsPage section="crew" onClose={() => undefined} />);

    const banner = await screen.findByText(/Oracle tool not installed\./);
    const status = banner.closest('[role="status"]');
    expect(status).toBeInTheDocument();
    expect(status).toHaveTextContent(/cargo install cargo-mutants/);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("renders surviving mutants and blocks-merge status in the live oracle report", async () => {
    mock.reset("crew-oracle-report");
    window.location.hash = "#/settings/crew/oracle/report";
    render(<SettingsPage section="crew" onClose={() => undefined} />);

    expect(await screen.findByText("Crew › Independent oracle › Report")).toBeVisible();
    expect(await screen.findByText("15 of 18 mutants killed; 3 survived.")).toBeVisible();
    expect(screen.getByText("Blocks merge")).toBeVisible();
    expect(screen.getByText("auth/rate-limit.ts:41")).toBeVisible();
    expect(screen.getByText("count > limit -> count >= limit")).toBeVisible();
    expect(oracleWrites()).toHaveLength(0);
  });

  it("keeps the editor open with the service refusal when person key is refused", async () => {
    mock.reset("crew-oracle-save-fails");
    const user = userEvent.setup();
    window.location.hash = "#/settings/crew/oracle";
    render(<SettingsPage section="crew" onClose={() => undefined} />);

    await user.click(await screen.findByRole("button", { name: "Configure" }));
    await user.click(screen.getByRole("button", { name: "Save" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Only a person can change this.");
    expect(screen.getByRole("button", { name: "Save" })).toBeInTheDocument();
  });

  it("rejects invalid task id before sending a network request", async () => {
    mock.reset("crew-oracle");
    await expect(oracleApi.taskReport("bad task id")).rejects.toThrow("That task’s id is not valid.");
    await expect(oracleApi.runTask("bad/id")).rejects.toThrow("That task’s id is not valid.");
    await waitFor(() => expect(vi.mocked(fetch)).not.toHaveBeenCalled());
  });
});
