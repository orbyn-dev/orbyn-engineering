import { render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { createIssuesMock, trackerFixtures } from "../../../../mock/issues";
import { setIssuesApi } from "../api";
import type { IssueSummary } from "../contract";
import { IssueRows } from "./IssueRows";
import { NotConnected } from "./IssueStates";

afterEach(() => {
  setIssuesApi(null);
  vi.restoreAllMocks();
});

const sample = (over: Partial<IssueSummary>): IssueSummary => ({
  tracker: "github", scope: "org/app", key: "1", display_key: "#1", title: "Fix crash",
  url: "https://github.com/org/app/issues/1", author: { login: "riley" },
  state: { category: "open", name: "Open" }, created_at: "2026-01-01T00:00:00Z", updated_at: "2026-01-01T00:00:00Z",
  assignees: [], labels: [], comment_count: 0, ...over,
});

it("gives each issue row's Start a thread and Copy link buttons distinct WCAG 2.5.3 accessible names", async () => {
  const issues = [
    sample({ tracker: "github", scope: "org/app", key: "1", display_key: "#1", title: "First" }),
    sample({ tracker: "forgejo", scope: "org/app", key: "1", display_key: "#1", title: "Second", url: "https://forgejo.example/org/app/issues/1" }),
    sample({ tracker: "linear", scope: "", key: "ORB-9", display_key: "ORB-9", title: "Third", url: "https://linear.app/org/issue/ORB-9" }),
  ];
  setIssuesApi(createIssuesMock({ issues, links: {} }));
  render(<IssueRows issues={issues} onOpen={vi.fn()} />);

  const firstStart = await screen.findByRole("button", { name: "Start a thread for #1 (GitHub, org/app)" });
  expect(firstStart).toHaveTextContent("Start a thread");
  expect(screen.getByRole("button", { name: "Copy link for #1 (GitHub, org/app)" })).toHaveTextContent("Copy link");

  const secondStart = screen.getByRole("button", { name: "Start a thread for #1 (Forgejo, org/app)" });
  expect(secondStart).toHaveTextContent("Start a thread");
  expect(screen.getByRole("button", { name: "Copy link for #1 (Forgejo, org/app)" })).toHaveTextContent("Copy link");

  const thirdStart = screen.getByRole("button", { name: "Start a thread for ORB-9 (Linear)" });
  expect(thirdStart).toHaveTextContent("Start a thread");
  expect(screen.getByRole("button", { name: "Copy link for ORB-9 (Linear)" })).toHaveTextContent("Copy link");
});

it("includes the tracker name in every Connect button's accessible name while keeping Connect visible", () => {
  render(<NotConnected rows={trackerFixtures().map((row) => ({ ...row, connected: false, scope: null }))} />);
  const list = screen.getByRole("list");
  for (const name of ["GitHub", "GitLab", "Azure DevOps", "Forgejo", "Linear"]) {
    const button = within(list).getByRole("button", { name: `Connect ${name}` });
    expect(button).toHaveTextContent("Connect");
  }
});
