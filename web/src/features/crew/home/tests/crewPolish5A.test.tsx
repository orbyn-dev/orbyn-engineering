import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { EngineStatus, Project } from "../../../../api/types";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../../../test-support";
import { ActivityRecords } from "../../nextgen/ActivityRecords";
import { CrewHome } from "../CrewHome";
import { CrewProjectSetup } from "../CrewProjectSetup";
import { useCrewProfiles } from "../crewProfileStore";

const project: Project = {
  id: "p-app",
  name: "orbyn-engineering",
  path: "/fixture/app",
  trusted: true,
  is_git: true,
  managed: false,
  scratch: false,
  created_at: "2026-11-01T00:00:00Z",
};

const engine = (id: string, name: string): EngineStatus =>
  ({
    id,
    name,
    tier: "cli",
    installed: true,
    path: `/usr/local/bin/${id}`,
    version: "1.0.0",
    auth: "logged_in",
    installer: "npm",
    latest: null,
    support: "supported",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: null,
    capabilities: {},
  }) as unknown as EngineStatus;

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew");
  window.location.hash = "#/crew/setup?project=p-app";
  useConnection.setState({ crewPreview: true, remote: false });
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  useWorkspace.setState({
    projects: { data: [project], error: null, loading: false },
    engines: {
      data: [engine("claude", "Claude Code"), engine("codex", "Codex")],
      error: null,
      loading: false,
    },
  });
});

describe("PR 5A Crew polish regressions (#4694)", () => {
  it("renders NarrowBack on phone setup, unifies proposal banner avatar, widens Effort, and keeps narrow filter pills compact", () => {
    setViewportWidth(390);
    try {
      const { container } = render(<CrewProjectSetup projectId="p-app" />);
      expect(screen.getByRole("link", { name: "Back to threads" })).toHaveAttribute("href", "#/");
      const bannerFace = container.querySelector(".ch-proposal-banner .bf-root");
      const tableChiefFace = container.querySelector('.ch-role-table .bf-root[data-role="chief_of_staff"]');
      expect(bannerFace).toHaveAttribute("data-shape", tableChiefFace?.getAttribute("data-shape") ?? "");
      expect(container.querySelectorAll(".ch-crumbs .ch-crumb-seg")).toHaveLength(2);
    } finally {
      setViewportWidth(1200);
    }
    const css = readFileSync(join(process.cwd(), "src/features/crew/home/crewHome.css"), "utf8");
    const setupCss = readFileSync(join(process.cwd(), "src/features/crew/redesign/crewSetup.css"), "utf8");
    const effortWidth = css.match(/\.ch-role-table th:nth-child\(4\)\s*\{\s*width:\s*(\d+)px;/);
    expect(Number(effortWidth?.[1] ?? 0)).toBeGreaterThanOrEqual(150);
    const roleWidth = css.match(/\.ch-role-table th:nth-child\(1\)\s*\{\s*width:\s*(\d+)%;/);
    expect(Number(roleWidth?.[1] ?? 0)).toBeGreaterThanOrEqual(20);
    expect(setupCss).toMatch(/@container roles \(width < 900px\)/);
    expect(css).toMatch(/\.ch-filter-pill\s*\{[^}]*white-space:\s*nowrap;/s);
    expect(css).toMatch(/@media \(max-width: 640px\)\s*\{[\s\S]*\.ch-filter-pill\s*\{\s*min-height:\s*32px;/);
  });

  it("styles destructive Stop as danger in CrewTaskDetailDrawer and Activity rows, and renders unified silhouettes", async () => {
    const user = userEvent.setup();
    render(<CrewHome initialTab="activity" />);

    const list = await screen.findByRole("list", { name: "Crew activity" });
    expect(list.querySelectorAll(".bf-root[data-shape]").length).toBeGreaterThan(0);

    const rowStopButtons = within(list).getAllByRole("button", { name: "Stop" });
    expect(rowStopButtons[0]).toHaveClass("btn-danger");
    expect(rowStopButtons[0]).not.toHaveClass("btn-quiet");

    const titleBtn = await within(list).findByRole("button", {
      name: "Use next in the auth redirect",
    });
    await user.click(titleBtn);

    const dialog = await screen.findByRole("dialog", { name: "Use next in the auth redirect" });
    const drawerStop = await within(dialog).findByRole("button", { name: "Stop" });
    expect(drawerStop).toHaveClass("btn-danger");
    expect(drawerStop).not.toHaveClass("btn-quiet");
    expect(dialog.querySelector(".ch-drawer-head .bf-root")).toHaveAttribute("data-shape");
  });

  it("replaces raw Rust enum identifiers in ActivityRecords Continuity receipt", async () => {
    render(<ActivityRecords projectId="p-app" />);
    expect(await screen.findByText(/Strict — keeps selected model/)).toBeVisible();
    expect(screen.getByText(/Pause for owner/)).toBeVisible();
    expect(document.body.textContent).not.toContain("NoSilentModelSwap");
    expect(document.body.textContent).not.toContain("PauseForOwner");
  });
});
