import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { Thread } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { changeSecretProject, changeSecretSurfaces } from "../../settings/api";
import { TopBar } from "../ThreadView";

vi.mock("./ThreadHeaderMenu", () => ({ ThreadHeaderMenu: () => null }));
vi.mock("./PullChip", () => ({ PullChip: () => null }));
vi.mock("../../issues", () => ({ IssueChip: () => null }));
vi.mock("../../family", () => ({ FamilyChip: () => null, FamilyLine: () => null }));

const makeThread = (projectId = "p-app"): Thread =>
  ({
    id: "t-redact-1",
    project_id: projectId,
    title: "Fix login redirect",
    engine: "claude",
    worktree: { branch: "fix/login" },
    active_run: null,
    last_run_state: null,
    lifecycle: { archived_at: null, settled_at: null },
  }) as unknown as Thread;

const draw = (thread = makeThread()) =>
  render(
    <TopBar
      thread={thread}
      project={null}
      detailsShown={false}
      panelShown={false}
      onToggleDetails={() => {}}
      onTogglePanel={() => {}}
    />,
  );

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
});

describe("redact-off-indicator", () => {
  it("hides the chip when redaction is on for the thread's project", async () => {
    draw();
    await waitFor(() => {
      expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url) === "/api/settings/secrets")).toBe(true);
    });
    expect(screen.queryByRole("link", { name: /Redaction off/ })).toBeNull();
    expect(screen.queryByText("Redaction off")).toBeNull();
  });

  it("shows a neutral Redaction off link in the thread title and opens the project settings", async () => {
    const user = userEvent.setup();
    await changeSecretProject("p-app", false);
    draw();
    const chip = await screen.findByRole("link", { name: /Redaction off/ });
    expect(chip).toBeVisible();
    expect(chip).toHaveTextContent("Redaction off");
    expect(chip).toHaveAttribute("title", "Redaction is off for this project");
    expect(chip).toHaveAttribute("href", "#/settings/secrets/projects-off");
    expect(chip).toHaveClass("page-sub-item", "redact-off-chip");
    expect(chip.className).not.toMatch(/(^|[-_\s])(danger|err|error|red)($|[-_\s])/i);

    const row = chip.parentElement!;
    expect(row).toHaveClass("page-sub");
    expect([...row.children].map((node) => node.textContent?.trim())).toEqual([
      "Redaction off",
    ]);
    expect(chip.closest("[data-topbar-slot]")).toHaveAttribute("data-topbar-slot", "title");
    const branch = screen.getByText("fix/login");
    expect(branch).toBeVisible();
    expect(branch.closest("[data-topbar-slot]")).toHaveAttribute("data-topbar-slot", "branch-diff");

    await user.click(chip);
    expect(window.location.hash).toBe("#/settings/secrets/projects-off");
  });

  it("does not show the chip on threads in another project whose redaction stays on", async () => {
    await changeSecretProject("p-app", false);
    draw(makeThread("p-other"));
    await waitFor(() => {
      expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url) === "/api/settings/secrets")).toBe(true);
    });
    expect(screen.queryByText("Redaction off")).toBeNull();
  });

  it("updates live when redaction is turned back on or when agents redaction is turned off globally", async () => {
    draw(makeThread("p-app"));
    expect(screen.queryByText("Redaction off")).toBeNull();

    await changeSecretSurfaces({ agents: false });
    expect(await screen.findByText("Redaction off")).toBeVisible();

    await changeSecretSurfaces({ agents: true });
    await waitFor(() => expect(screen.queryByText("Redaction off")).toBeNull());
  });

  it("renders nothing when /api/settings/secrets fails", async () => {
    mock.fail("/api/settings/secrets", 1, 500, "internal", "Unavailable");
    draw();
    await waitFor(() => {
      expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url) === "/api/settings/secrets")).toBe(true);
    });
    expect(screen.queryByText("Redaction off")).toBeNull();
  });
});
