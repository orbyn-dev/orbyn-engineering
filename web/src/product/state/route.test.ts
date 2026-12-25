import { act, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { canonicalCrewRoute, closeSettings, CREW_HOME_TABS, navigate, parseRoute, routeHref, type Route } from "./route";

describe("routes", () => {
  it.each<Route>([
    { name: "home" },
    { name: "tasks" },
    { name: "tasks", task: "task/1 x" },
    { name: "tasks", task: "task/2", edit: true },
    { name: "memory" },
    { name: "gate" },
    { name: "inspect" },
    { name: "plugins" },
    { name: "plugins", plugin: "streaming_voice" },
    { name: "plugins", plugin: "computer_use" },
    { name: "plugins", plugin: "mcp:github" },
    { name: "security-review" },
    { name: "security-review", reportId: "rep/1" },
    { name: "security-review", reportId: "rep/1", findingId: "finding/2" },
    { name: "welcome" },
    { name: "crew", tab: "activity", task: `sha256:${"a".repeat(64)}` },
    { name: "crew", tab: "activity", task: "task_1-a.b" },
    { name: "crew", tab: "activity", filter: "reviewer", task: "task-1", repo: "p/app" },
    { name: "skills" },
    { name: "skills", skill: "a/b x?#" },
    { name: "pulls" },
    { name: "pulls", project: "p/1 x", number: 42 },
    { name: "pulls", project: "p/1 x", number: 42, run: true },
    { name: "pulls", project: "p/1 x", number: 42, repo: "r/2 y" },
    { name: "pulls", project: "p/1 x", number: 42, run: true, repo: "r/2 y" },
    { name: "pulls", project: "p/1 x", branch: "feat/log in x?#" },
    { name: "issues" },
    { name: "issues", tracker: "github", scope: "orbyn-dev/orbyn engineering", key: "ORB 87/#1" },
    { name: "thread", id: "t/1 x" },
    { name: "new", projectId: null },
    { name: "new", projectId: "p1" },
    { name: "trust", projectId: "p", threadId: null },
    { name: "trust", projectId: "p", threadId: "t" },
    { name: "settings", section: null },
    { name: "settings", section: "maintenance" },
    { name: "settings", section: "general", row: "search-engine" },
    { name: "settings", section: "general", machine: "remote/missing" },
    { name: "settings", section: "providers", tab: "git-prs" },
    { name: "settings", section: "providers", providerView: "add-provider" },
    { name: "settings", section: "providers", providerView: "registry" },
    { name: "settings", section: "providers", provider: "claude" },
    { name: "settings", section: "providers", tab: "worktrees", selection: { kind: "project_group", group_key: "group:/one?x" } },
    { name: "settings", section: "general", selection: { kind: "checkout", group_key: "group:/one", project_id: "id/2" } },
    { name: "archive" },
    { name: "settings", section: "crew", crewPage: "areas" },
    { name: "settings", section: "crew", crewPage: "areas", repo: "p/app" },
    { name: "settings", section: "crew", crewPage: "capacity" },
    { name: "settings", section: "crew", crewPage: "coverage" },
    { name: "settings", section: "crew", crewPage: "coverage", repo: "p/app" },
    { name: "settings", section: "crew", crewPage: "coverage", repo: "p/app", from: "capacity" },
    { name: "settings", section: "crew", crewPage: "coverage", repo: "p/app", area: "web/auth" },
    { name: "settings", section: "crew", crewPage: "coverage", repo: "p/app", from: "capacity", area: "web/auth" },
    { name: "settings", section: "crew", crewPage: "coverage", from: "escapes" },
    { name: "settings", section: "crew", crewPage: "capacity", repo: "p/app" },
    { name: "crew", tab: "team" },
    { name: "crew", tab: "activity" },
    { name: "crew", tab: "activity", filter: "reviewer" },
    { name: "crew", tab: "inbox" },
    { name: "crew", tab: "setup" },
    { name: "crew", tab: "setup", repo: "p/app" },
    { name: "settings", section: "crew", crewPage: "escapes" },
    { name: "settings", section: "crew", crewPage: "escapes", repo: "p/app" },
    { name: "settings", section: "crew", crewPage: "possible", repo: "p/app" },
    { name: "settings", section: "crew", crewPage: "escape-dashboard", repo: "p/app" },
    { name: "settings", section: "crew", crewPage: "escape", id: "esc/1" },
    { name: "settings", section: "crew", crewPage: "lessons", repo: "p/app" },
    { name: "settings", section: "crew", crewPage: "lesson", repo: "p/app", id: "les/1" },
    { name: "settings", section: "crew", crewPage: "lesson-add", repo: "p/app" },
    { name: "settings", section: "crew", crewPage: "skill-proposal", repo: "p/app", id: "prop/1" },
  ])("round-trips %j", (route) => {
    expect(parseRoute(routeHref(route))).toEqual(route);
  });

  it("puts the lessons list, one lesson and the add page at their own addresses", () => {
    expect(routeHref({ name: "settings", section: "crew", crewPage: "lessons", repo: "p/app" })).toBe("#/settings/crew/lessons?repo=p%2Fapp");
    expect(routeHref({ name: "settings", section: "crew", crewPage: "lesson", repo: "p/app", id: "les/1" })).toBe("#/settings/crew/lessons/lesson?repo=p%2Fapp&id=les%2F1");
    expect(routeHref({ name: "settings", section: "crew", crewPage: "lesson-add", repo: "p/app" })).toBe("#/settings/crew/lessons/add?repo=p%2Fapp");
    expect(parseRoute("#/settings/crew/lessons/nope")).toEqual({ name: "settings", section: "crew", unknownCrewPage: true, crewPage: "lessons" });
    expect(routeHref({ name: "settings", section: "crew", crewPage: "skill-proposal", repo: "p/app", id: "prop/1" })).toBe("#/settings/crew/lessons/proposal?repo=p%2Fapp&id=prop%2F1");
  });

  it("keeps the Crew entry pages at their own addresses and an unknown sub-page at its parent", () => {
    expect(routeHref({ name: "settings", section: "crew", crewPage: "escapes" })).toBe("#/settings/crew/escapes");
    expect(routeHref({ name: "settings", section: "crew", crewPage: "coverage" })).toBe("#/settings/crew/capacity/coverage");
    expect(routeHref({ name: "settings", section: "crew", crewPage: "escape", id: "a b" })).toBe("#/settings/crew/escapes/detail?id=a+b");
    expect(parseRoute("#/settings/crew/areas/xyz")).toEqual({ name: "settings", section: "crew", unknownCrewPage: true, crewPage: "areas" });
    expect(parseRoute("#/settings/crew/capacity/xyz")).toEqual({ name: "settings", section: "crew", unknownCrewPage: true, crewPage: "capacity" });
    expect(parseRoute("#/settings/crew/nope")).toEqual({ name: "settings", section: "crew", unknownCrewPage: true });
    // An id belongs only to the pages that name one.
    expect(parseRoute("#/settings/crew/escapes?id=x")).toEqual({ name: "settings", section: "crew", crewPage: "escapes" });
  });

  it("retires dead Crew Settings pages to the parent Crew page with the unavailable note", () => {
    for (const path of ["areas/thresholds", "escapes/settings", "oracle", "oracle/report", "backtest", "backtest/estimate", "backtest/report"]) {
      expect(parseRoute(`#/settings/crew/${path}?repo=p-app&id=run-4n`)).toEqual({
        name: "settings",
        section: "crew",
        unknownCrewPage: true,
      });
    }
  });

  it("defaults #/crew to team, keeps #/crew/setup?project= round-tripping, and canonicalizes activity params", () => {
    expect(CREW_HOME_TABS).toEqual(["team", "activity", "inbox"]);
    expect(parseRoute("#/crew")).toEqual({ name: "crew", tab: "team" });
    expect(parseRoute("#/crew/unknown")).toEqual({ name: "crew", tab: "team" });
    for (const tab of ["team", "activity", "inbox"] as const) {
      const route = { name: "crew", tab, repo: "p/app" } as const;
      expect(routeHref(route)).toBe(`#/crew/${tab}?project=p%2Fapp`);
      expect(parseRoute(routeHref(route))).toEqual(route);
    }
    expect(routeHref({ name: "crew", tab: "team" })).toBe("#/crew/team");
    expect(routeHref({ name: "crew", tab: "inbox" })).toBe("#/crew/inbox");
    expect(routeHref({ name: "crew", tab: "activity" })).toBe("#/crew/activity");
    expect(routeHref({ name: "crew", tab: "activity", filter: "reviewer" })).toBe("#/crew/activity?filter=reviewer");
    expect(routeHref({ name: "crew", tab: "activity", task: "task-1", repo: "p/app" })).toBe("#/crew/activity?task=task-1&project=p%2Fapp");
    expect(parseRoute("#/crew/activity?filter=reviewer")).toEqual({ name: "crew", tab: "activity", filter: "reviewer" });
    expect(parseRoute("#/crew/activity?role=reviewer&task=task-1&project=p%2Fapp")).toEqual({ name: "crew", tab: "activity", filter: "reviewer", task: "task-1", repo: "p/app" });
    expect(parseRoute("#/crew/activity?repo=p%2Fapp&task=bad/id")).toEqual({ name: "crew", tab: "activity", repo: "p/app" });
    expect(parseRoute("#/crew/review-gate")).toEqual({ name: "crew", tab: "activity", filter: "reviewer" });
    expect(parseRoute("#/crew/review_gate")).toEqual({ name: "crew", tab: "activity", filter: "reviewer" });
    expect(routeHref({ name: "crew", tab: "setup" })).toBe("#/crew/setup");
    expect(routeHref({ name: "crew", tab: "setup", repo: "p/app" })).toBe("#/crew/setup?project=p%2Fapp");
    expect(parseRoute("#/crew/setup?project=p%2Fapp")).toEqual({ name: "crew", tab: "setup", repo: "p/app" });
    expect(parseRoute("#/crew/setup?project=")).toEqual({ name: "crew", tab: "setup" });
  });

  it("canonicalizes legacy 9-tab Crew routes and Settings dashboard links to the 3-tab Crew home", () => {
    expect(canonicalCrewRoute({ name: "crew", tab: "trust" })).toEqual({ name: "crew", tab: "team" });
    expect(canonicalCrewRoute({ name: "crew", tab: "approvals" })).toEqual({ name: "crew", tab: "inbox" });
    expect(canonicalCrewRoute({ name: "crew", tab: "review", repo: "p/app" })).toEqual({ name: "crew", tab: "activity", filter: "reviewer", repo: "p/app" });
    expect(canonicalCrewRoute({ name: "crew", tab: "flow", task: "task-1" })).toEqual({ name: "crew", tab: "activity", task: "task-1" });
    expect(canonicalCrewRoute({ name: "crew", tab: "background", task: "bad/id" })).toEqual({ name: "crew", tab: "activity", filter: "watches" });

    expect(routeHref({ name: "crew", tab: "trust" })).toBe("#/crew/team");
    expect(routeHref({ name: "crew", tab: "approvals" })).toBe("#/crew/inbox");
    expect(routeHref({ name: "crew", tab: "approvals", task: "task-1" })).toBe("#/crew/inbox");
    expect(routeHref({ name: "crew", tab: "review" })).toBe("#/crew/activity?filter=reviewer");
    expect(routeHref({ name: "crew", tab: "review", view: "merge-queue" })).toBe("#/crew/activity?filter=reviewer&view=merge-queue");
    expect(canonicalCrewRoute({ name: "crew", tab: "review", view: "merge-queue" })).toEqual({ name: "crew", tab: "activity", filter: "reviewer", view: "merge-queue" });
    expect(routeHref({ name: "crew", tab: "review", view: "dashboard", repo: "p/app", days: 30 })).toBe("#/crew/activity?filter=reviewer&view=dashboard&project=p%2Fapp");
    expect(routeHref({ name: "crew", tab: "flow", task: "task-1" })).toBe("#/crew/activity?task=task-1");

    expect(parseRoute("#/crew/trust")).toEqual({ name: "crew", tab: "team" });
    expect(parseRoute("#/crew/approvals")).toEqual({ name: "crew", tab: "inbox" });
    expect(parseRoute("#/crew/flow")).toEqual({ name: "crew", tab: "activity" });
    expect(parseRoute("#/crew/flow/task/task-1")).toEqual({ name: "crew", tab: "activity", task: "task-1" });
    expect(parseRoute("#/crew/board")).toEqual({ name: "crew", tab: "activity" });
    expect(parseRoute("#/crew/board/dashboard")).toEqual({ name: "crew", tab: "activity" });
    expect(parseRoute("#/crew/board/merge-queue")).toEqual({ name: "crew", tab: "activity" });
    expect(parseRoute("#/crew/map")).toEqual({ name: "crew", tab: "activity" });
    expect(parseRoute("#/crew/lanes")).toEqual({ name: "crew", tab: "activity" });
    expect(parseRoute("#/crew/background")).toEqual({ name: "crew", tab: "activity", filter: "watches" });
    expect(parseRoute("#/crew/review")).toEqual({ name: "crew", tab: "activity", filter: "reviewer" });
    expect(parseRoute("#/crew/review/merge-queue")).toEqual({ name: "crew", tab: "activity", filter: "reviewer", view: "merge-queue" });
    expect(parseRoute("#/crew/review/digest")).toEqual({ name: "crew", tab: "activity", filter: "reviewer", view: "digest" });
    expect(parseRoute("#/crew/review/dashboard?repo=p%2Fapp&days=30")).toEqual({ name: "crew", tab: "activity", filter: "reviewer", view: "dashboard", repo: "p/app" });
    expect(parseRoute("#/crew/review/dashboard?project=p%2Fapp")).toEqual({ name: "crew", tab: "activity", filter: "reviewer", view: "dashboard", repo: "p/app" });
    expect(parseRoute("#/crew/review/dashboard?repo=")).toEqual({ name: "crew", tab: "activity", filter: "reviewer", view: "dashboard" });
    expect(parseRoute("#/crew/activity?filter=reviewer&view=merge-queue")).toEqual({ name: "crew", tab: "activity", filter: "reviewer", view: "merge-queue" });

    // The old Settings Dashboard addresses redirect to Crew Activity filtered to Reviewer.
    expect(parseRoute("#/settings/crew/dashboard?repo=p%2Fapp&days=90")).toEqual({ name: "crew", tab: "activity", filter: "reviewer", repo: "p/app" });
    expect(parseRoute("#/settings/crew/dashboard?repo=%20%20")).toEqual({ name: "crew", tab: "activity", filter: "reviewer" });
    expect(parseRoute("#/settings/crew/dashboard")).toEqual({ name: "crew", tab: "activity", filter: "reviewer" });
    expect(parseRoute("#/settings/crew/dashboard/xyz")).toEqual({ name: "settings", section: "crew", unknownCrewPage: true });
    expect(parseRoute("#/settings/crew/dashboard/?repo=p%2Fapp")).toEqual({ name: "crew", tab: "activity", filter: "reviewer", repo: "p/app" });
    expect(parseRoute("#/settings//crew/dashboard/")).toEqual({ name: "crew", tab: "activity", filter: "reviewer" });
    expect(parseRoute("#/settings/crew/%64ashboard?repo=p%2Fapp")).toEqual({ name: "crew", tab: "activity", filter: "reviewer", repo: "p/app" });
  });

  it("names the new escape pages and where the coverage map was opened from, and nothing else", () => {
    expect(routeHref({ name: "settings", section: "crew", crewPage: "possible" })).toBe("#/settings/crew/escapes/possible");
    expect(routeHref({ name: "settings", section: "crew", crewPage: "escape-dashboard", repo: "p-app" })).toBe("#/settings/crew/escapes/dashboard?repo=p-app");
    // The escape Dashboard is its own page: the Review tab's dashboard keeps its own address.
    expect(parseRoute("#/settings/crew/escapes/dashboard")).toEqual({ name: "settings", section: "crew", crewPage: "escape-dashboard" });
    expect(routeHref({ name: "settings", section: "crew", crewPage: "coverage", repo: "p-app", from: "escapes" })).toBe("#/settings/crew/capacity/coverage?repo=p-app&from=escapes");
    // The origin belongs to the coverage page only, and only the two known origins are read: anything else is no origin.
    expect(routeHref({ name: "settings", section: "crew", crewPage: "escapes", from: "capacity" })).toBe("#/settings/crew/escapes");
    expect(parseRoute("#/settings/crew/capacity/coverage?from=capacity")).toEqual({ name: "settings", section: "crew", crewPage: "coverage", from: "capacity" });
    expect(parseRoute("#/settings/crew/capacity/coverage?from=elsewhere")).toEqual({ name: "settings", section: "crew", crewPage: "coverage" });
    expect(parseRoute("#/settings/crew/capacity/coverage?from=")).toEqual({ name: "settings", section: "crew", crewPage: "coverage" });
    expect(parseRoute("#/settings/crew/escapes?from=capacity")).toEqual({ name: "settings", section: "crew", crewPage: "escapes" });
    // Area drill-down query param belongs to coverage only and ignores empty values.
    expect(routeHref({ name: "settings", section: "crew", crewPage: "coverage", repo: "p-app", area: "web/auth" })).toBe("#/settings/crew/capacity/coverage?repo=p-app&area=web%2Fauth");
    expect(parseRoute("#/settings/crew/capacity/coverage?repo=p-app&area=web%2Fauth")).toEqual({ name: "settings", section: "crew", crewPage: "coverage", repo: "p-app", area: "web/auth" });
    expect(parseRoute("#/settings/crew/capacity/coverage?area=")).toEqual({ name: "settings", section: "crew", crewPage: "coverage" });
    expect(parseRoute("#/settings/crew/escapes?area=web%2Fauth")).toEqual({ name: "settings", section: "crew", crewPage: "escapes" });
  });

  it("reads a row key from a Settings address, only a plain one, and redirects retired theme-editor to General", () => {
    expect(parseRoute("#/settings/chat/search-engine")).toEqual({ name: "settings", section: "general", row: "search-engine" });
    expect(parseRoute("#/settings/appearance/theme-editor")).toEqual({ name: "settings", section: "general" });
    expect(parseRoute("#/settings/appearance/theme-editor?machine=away&project=g")).toEqual({
      name: "settings", section: "general", machine: "away", selection: { kind: "project_group", group_key: "g" },
    });
    expect(routeHref({ name: "settings", section: "appearance", sub: "theme-editor" })).toBe("#/settings/appearance");
    for (const bad of ["__proto__", "Search_Engine", "a%2Fb", "a b", "-a", "a--b", "a".repeat(5) + "-", ""]) {
      expect(parseRoute(`#/settings/chat/${bad}`)).toEqual({ name: "settings", section: "general" });
    }
    expect(parseRoute("#/settings/crew/search-engine")).toEqual({ name: "settings", section: "crew", unknownCrewPage: true });
    expect(routeHref({ name: "settings", section: "chat", row: "__proto__" })).toBe("#/settings/chat");
  });

  it("falls back to the list for a pull request link without a number", () => {
    expect(parseRoute("#/pulls/p1")).toEqual({ name: "pulls" });
    expect(parseRoute("#/pulls/p1/abc")).toEqual({ name: "pulls" });
  });

  it("names the Run tab the list's marker asked for, and only that word", () => {
    expect(routeHref({ name: "pulls", project: "p1", number: 42, run: true })).toBe("#/pulls/p1/42?run=1");
    expect(routeHref({ name: "pulls", project: "p1", number: 42 })).toBe("#/pulls/p1/42");
    // Any other search names no tab: the detail page opens on its first one.
    expect(parseRoute("#/pulls/p1/42?run=0")).toEqual({ name: "pulls", project: "p1", number: 42 });
  });

  it("names the repository of a project's other repository in the address, and the project's own in none", () => {
    expect(routeHref({ name: "pulls", project: "p1", number: 7, repo: "r2" })).toBe("#/pulls/p1/7?repo=r2");
    expect(routeHref({ name: "pulls", project: "p1", number: 7, run: true, repo: "r2" })).toBe("#/pulls/p1/7?run=1&repo=r2");
    // An older link names no repository, so it opens the project's own.
    expect(parseRoute("#/pulls/p1/7")).toEqual({ name: "pulls", project: "p1", number: 7 });
    expect(parseRoute("#/pulls/p1/7?repo=r2")).toEqual({ name: "pulls", project: "p1", number: 7, repo: "r2" });
    expect(parseRoute("#/pulls/p1/7?repo=")).toEqual({ name: "pulls", project: "p1", number: 7 });
  });

  it("reads a branch that has no pull request yet", () => {
    expect(parseRoute("#/pulls/p1/branch/feat%2Flogin")).toEqual({ name: "pulls", project: "p1", branch: "feat/login" });
    // `branch` with no name is not a branch route; it falls back to the list.
    expect(parseRoute("#/pulls/p1/branch")).toEqual({ name: "pulls" });
  });

  it("falls back to the issue list for an issue link without a key", () => {
    expect(parseRoute("#/issues/github")).toEqual({ name: "issues" });
    // A key is unique only within a scope, so a link without one is the list.
    expect(parseRoute("#/issues/github/412")).toEqual({ name: "issues" });
    expect(parseRoute("#/issues/github/orbyn-dev%2Forbyn-engineering/412")).toEqual({ name: "issues", tracker: "github", scope: "orbyn-dev/orbyn-engineering", key: "412" });
    expect(routeHref({ name: "issues", tracker: "github", scope: "orbyn-dev/orbyn-engineering", key: "412" })).toBe("#/issues/github/orbyn-dev%2Forbyn-engineering/412");
  });

  it("refuses malformed or action-bearing Crew task locators, as a not-found address", () => {
    for (const part of ["", ".", "..", "%2Ehidden", "a/b", "a/", "a%2Fb", "a%5Cb", "a%252Fb", "a%3Fb", "a%23b", "a%00b", "a%20b", "a%", "a?once=1", "a#publish", "a/publish", "a".repeat(97)]) {
      const route = parseRoute(`#/crew/flow/task/${part}`);
      expect(route.name).toBe("not-found");
      expect(route).not.toEqual({ name: "home" });
    }
    expect(parseRoute("#/crew/flow/task/")).toEqual({ name: "not-found", path: "crew/flow/task/" });
    expect(routeHref({name:"crew",tab:"flow",task:"a/b"})).toBe("#/");
    expect(routeHref({name:"crew",tab:"activity",task:"a/b"})).toBe("#/");
    expect(routeHref({name:"crew",tab:"approvals",task:"task-1"})).toBe("#/crew/inbox");
  });

  it("preserves explicit malformed IDs and selection across settings navigation", () => {
    expect(parseRoute("#/settings/source-control?tab=worktrees&project=g?bad")).toEqual({ name: "settings", section: "providers", tab: "worktrees", selection: { kind: "project_group", group_key: "g?bad" } });
    expect(parseRoute("#/settings/source-control?tab=worktrees&checkout=gone")).toEqual({ name: "settings", section: "providers", tab: "worktrees", selection: { kind: "checkout", group_key: "", project_id: "gone" } });
    expect(parseRoute("#/settings/source-control?project=")).toEqual({ name: "settings", section: "providers", tab: "git-prs", selection: { kind: "project_group", group_key: "" } });
    window.location.hash = "#/settings/source-control?project=g&checkout=p";
    navigate({ name: "settings", section: "chat" });
    expect(window.location.hash).toBe("#/settings/chat?project=g&checkout=p");
    window.location.hash = "#/settings/source-control?machine=missing&project=g";
    navigate({ name: "settings", section: "chat" });
    expect(parseRoute(window.location.hash)).toEqual({ name: "settings", section: "general", machine: "missing", selection: { kind: "project_group", group_key: "g" } });
    navigate({ name: "settings", section: "chat", selection: undefined });
    expect(window.location.hash).toBe("#/settings/chat");
  });

  it("redirects retired threads routes and renamed chat row links cleanly while preserving scope", () => {
    expect(parseRoute("#/settings/threads")).toEqual({ name: "settings", section: "general" });
    expect(parseRoute("#/settings/threads/recover-context?project=g&checkout=p")).toEqual({
      name: "settings", section: "general", row: "recover-context",
      selection: { kind: "checkout", group_key: "g", project_id: "p" },
    });
    expect(parseRoute("#/settings/threads/settle-idle-threads?machine=away")).toEqual({
      name: "settings", section: "general", row: "settle-idle-threads", machine: "away",
    });
    for (const dropped of ["group-by-project", "add-a-preset", "text-generators", "continue-after-update"]) {
      expect(parseRoute(`#/settings/threads/${dropped}`)).toEqual({ name: "settings", section: "general" });
    }
    expect(parseRoute("#/settings/threads/title-instructions")).toEqual({ name: "settings", section: "general", row: "name-new-threads" });
    expect(parseRoute("#/settings/chat/while-a-turn-runs-enter")).toEqual({ name: "settings", section: "general", row: "enter-while-running" });
    expect(parseRoute("#/settings/chat/warm-next-turn")).toEqual({ name: "settings", section: "providers" });
  });

  it("redirects retired diffs and worktrees routes to Providers & Models while preserving scope and rows", () => {
    expect(parseRoute("#/settings/diffs")).toEqual({ name: "settings", section: "providers", tab: "git-prs" });
    expect(parseRoute("#/settings/diffs/merge-method?project=g")).toEqual({ name: "settings", section: "providers", tab: "git-prs", row: "merge-method", selection: { kind: "project_group", group_key: "g" } });
    expect(parseRoute("#/settings/diffs/diff-view")).toEqual({ name: "settings", section: "providers", tab: "git-prs" });
    expect(parseRoute("#/settings/diffs/remove-agent-credits-on-merge")).toEqual({ name: "settings", section: "providers", tab: "git-prs", row: "coauthor-attribution" });
    expect(parseRoute("#/settings/diffs/guide-model")).toEqual({ name: "settings", section: "providers", tab: "git-prs", row: "review-guides" });
    expect(parseRoute("#/settings/diffs/guide-instructions")).toEqual({ name: "settings", section: "providers", tab: "git-prs", row: "review-guides" });
    expect(parseRoute("#/settings/worktrees")).toEqual({ name: "settings", section: "providers", tab: "worktrees" });
    expect(parseRoute("#/settings/worktrees/branch-prefix?project=g&checkout=p")).toEqual({
      name: "settings", section: "providers", tab: "worktrees", row: "branch-prefix",
      selection: { kind: "checkout", group_key: "g", project_id: "p" },
    });
    expect(parseRoute("#/settings/worktrees/naming")).toEqual({ name: "settings", section: "providers", tab: "worktrees", row: "branch-naming" });
    expect(parseRoute("#/settings/general/poll-pull-requests")).toEqual({ name: "settings", section: "providers", row: "poll-pull-requests" });
    expect(parseRoute("#/settings/general/quick-launcher")).toEqual({ name: "settings", section: "keybindings", row: "quick-launcher" });
    expect(parseRoute("#/settings/maintenance/quick-launcher")).toEqual({ name: "settings", section: "maintenance", row: "quick-launcher" });
    expect(parseRoute("#/settings/safety/protected-apps")).toEqual({ name: "settings", section: "safety", row: "protected-apps" });
    expect(routeHref({ name: "settings", section: "source-control", tab: "worktrees" })).toBe("#/settings/source-control?tab=worktrees");
    expect(routeHref({ name: "settings", section: "source-control", tab: "git-prs" })).toBe("#/settings/source-control");
  });

  it("redirects retired Settings sections (connections, tools, labs, tasks, browser, archive) cleanly without 404", () => {
    expect(parseRoute("#/settings/connections")).toEqual({ name: "settings", section: "maintenance" });
    expect(parseRoute("#/settings/about")).toEqual({ name: "settings", section: "maintenance" });
    expect(parseRoute("#/settings/about/triage")).toEqual({ name: "settings", section: "maintenance", row: "triage" });
    expect(parseRoute("#/settings/about/app-update-mode")).toEqual({ name: "settings", section: "maintenance", row: "app-update-mode" });
    expect(parseRoute("#/settings/about/constructor")).toEqual({ name: "settings", section: "maintenance" });
    expect(parseRoute("#/settings/appearance/default-theme")).toEqual({ name: "settings", section: "maintenance", row: "default-theme" });
    expect(parseRoute("#/settings/appearance/environment-icon")).toEqual({ name: "settings", section: "maintenance", row: "environment-icon" });
    expect(parseRoute("#/settings/tools")).toEqual({ name: "plugins", plugin: "mcp" });
    expect(parseRoute("#/settings/tools/streaming-voice")).toEqual({ name: "plugins", plugin: "streaming_voice" });
    expect(parseRoute("#/settings/tools/computer-use")).toEqual({ name: "plugins", plugin: "computer_use" });
    expect(parseRoute("#/settings/browser")).toEqual({ name: "plugins", plugin: "browser" });
    expect(parseRoute("#/settings/labs")).toEqual({ name: "plugins", plugin: "labs" });
    expect(parseRoute("#/settings/labs/multiline-rows")).toEqual({ name: "settings", section: "general", row: "wrap-titles" });
    expect(parseRoute("#/settings/labs/context-window-indicator")).toEqual({ name: "settings", section: "general", row: "context-window-indicator" });
    expect(parseRoute("#/settings/tasks")).toEqual({ name: "tasks" });
    expect(parseRoute("#/settings/tasks?task=")).toEqual({ name: "tasks", task: "" });
    expect(parseRoute("#/settings/tasks?task=a%2Fb&edit=1")).toEqual({ name: "tasks", task: "a/b", edit: true });
    expect(parseRoute("#/settings/tasks/notify-runs?project=g")).toEqual({ name: "tasks" });
    expect(parseRoute("#/settings/archive")).toEqual({ name: "archive" });
  });

  it("redirects retired theme-editor to General and keeps an unknown page name as data, never as a lookup key", () => {
    expect(parseRoute("#/settings/appearance/theme-editor")).toEqual({ name: "settings", section: "general" });
    // A sub-page the section does not have is read as a row key, which Settings looks up and ignores when it has no such row.
    expect(parseRoute("#/settings/appearance/nope")).toEqual({ name: "settings", section: "general", row: "nope" });
    expect(parseRoute("#/settings/chat/theme-editor")).toEqual({ name: "settings", section: "general", row: "theme-editor" });
    expect(routeHref({ name: "settings", section: "chat", sub: "theme-editor" })).toBe("#/settings/chat");
    for (const name of ["__proto__", "constructor", "toString", "hasOwnProperty"]) {
      expect(parseRoute(`#/settings/${name}`)).toEqual({ name: "settings", section: null, unknown: name });
      // A row key is data: it is never a property name on anything (Settings keeps its rows in a Map).
      expect(parseRoute(`#/settings/appearance/${name}`)).toEqual(name === "constructor" ? { name: "settings", section: "general", row: name } : { name: "settings", section: "general" });
    }
    // The note is shown once; an address never carries it.
    expect(routeHref({ name: "settings", section: null, unknown: "voice" })).toBe("#/settings");
  });

  it("reads an address that names no screen as not found, and unknown sections as none", () => {
    expect(parseRoute("#/nowhere")).toEqual({ name: "not-found", path: "nowhere" });
    expect(parseRoute("#/settings/nope")).toEqual({ name: "settings", section: null, unknown: "nope" });
    expect(routeHref({ name: "gate" })).toBe("#/gate");
    expect(routeHref({ name: "pulls", tab: "gate" })).toBe("#/pulls?tab=gate");
    expect(parseRoute("#/pulls?tab=gate")).toEqual({ name: "pulls", tab: "gate" });
    expect(parseRoute("#/gate")).toEqual({ name: "gate" });
    expect(parseRoute("#/gate/")).toEqual({ name: "gate" });
    expect(parseRoute("#/review-gate")).toEqual({ name: "gate" });
    expect(parseRoute("#/review-gate/")).toEqual({ name: "gate" });
  });

  it("parses and serializes #/plugins routes and URL-encoded plugin IDs", () => {
    expect(routeHref({ name: "plugins" })).toBe("#/plugins");
    expect(routeHref({ name: "plugins", plugin: "streaming_voice" })).toBe("#/plugins/streaming_voice");
    expect(routeHref({ name: "plugins", plugin: "computer_use" })).toBe("#/plugins/computer_use");
    expect(routeHref({ name: "plugins", plugin: "mcp:github" })).toBe("#/plugins/mcp%3Agithub");

    expect(parseRoute("#/plugins")).toEqual({ name: "plugins" });
    expect(parseRoute("#/plugins/")).toEqual({ name: "plugins" });
    expect(parseRoute("#/plugins/%20%20")).toEqual({ name: "plugins" });
    expect(parseRoute("#/plugins/streaming_voice")).toEqual({ name: "plugins", plugin: "streaming_voice" });
    expect(parseRoute("#/plugins/computer_use")).toEqual({ name: "plugins", plugin: "computer_use" });
    expect(parseRoute("#/plugins/mcp%3Agithub")).toEqual({ name: "plugins", plugin: "mcp:github" });
  });
});

describe("an address that names no screen", () => {
  it("is a not-found route that keeps the address, never another page's fallback", () => {
    expect(parseRoute("#/nonsense")).toEqual({ name: "not-found", path: "nonsense" });
    expect(parseRoute("#/nowhere/deeper?from=chat")).toEqual({ name: "not-found", path: "nowhere/deeper" });
    expect(parseRoute("#/crew/flow/task/!!!")).toEqual({ name: "not-found", path: "crew/flow/task/!!!" });
    // The negative: an unknown path is not quietly read as the home page with the bad address left in place.
    expect(parseRoute("#/nonsense").name).not.toBe("home");
    expect(parseRoute("#/crew/flow/task/!!!").name).not.toBe("home");
    // A root address still is home: nothing was asked for, so nothing is missing.
    expect(parseRoute("#/")).toEqual({ name: "home" });
    expect(parseRoute("")).toEqual({ name: "home" });
  });

  it("keeps its own address, so the page can show what was asked for", () => {
    expect(routeHref({ name: "not-found", path: "nowhere/deeper" })).toBe("#/nowhere/deeper");
    expect(parseRoute(routeHref(parseRoute("#/does/not/exist")))).toEqual({ name: "not-found", path: "does/not/exist" });
  });
});

describe("closing Settings", () => {
  const settle = async () => {
    await act(async () => {
      window.dispatchEvent(new HashChangeEvent("hashchange"));
      await Promise.resolve();
      await Promise.resolve();
    });
  };

  it("goes back to the page it covered, adding no entry to back out of", async () => {
    window.location.hash = "#/usage";
    await settle();
    window.location.hash = "#/threads/t-done";
    await settle();
    const page = window.location.hash;
    const length = window.history.length;

    navigate({ name: "settings", section: "chat" });
    expect(parseRoute(window.location.hash)).toEqual({ name: "settings", section: "general" });
    // A move inside Settings holds that same entry: Back out of Settings is the page, not the section before.
    navigate({ name: "settings", section: "appearance" });
    expect(window.history.length).toBe(length + 1);

    closeSettings({ name: "thread", id: "t-done" });
    await waitFor(() => expect(parseRoute(window.location.hash)).toEqual({ name: "thread", id: "t-done" }));
    expect(window.location.hash).toBe(page);
    // Closing added nothing: one entry for the visit, and no second one to walk back out of.
    expect(window.history.length).toBe(length + 1);
    expect(window.history.length).not.toBe(length + 2);
    expect(window.history.state).not.toMatchObject({ orbynSettings: true });

    // The negative the issue reported: Back from here must not land on Settings again.
    window.history.back();
    await waitFor(() => expect(parseRoute(window.location.hash)).toEqual({ name: "usage" }));
  });

  it.each([undefined, "p-site"])("keeps Crew scope %s across browser Back and closes to the workspace", async (repo) => {
    window.history.replaceState(null, "", "#/threads/t-crew");
    navigate({ name: "settings", section: "crew" });
    if (repo) navigate({ name: "settings", section: "crew", repo });
    const root = window.location.hash;
    const project = repo ?? "p-app";
    navigate({ name: "settings", section: "crew", crewPage: "areas", repo: project });
    expect(window.location.hash).toBe(`#/settings/crew/areas?repo=${project}`);
    window.history.back();
    await waitFor(() => expect(window.location.hash).toBe(root));
    navigate({ name: "settings", section: "crew", crewPage: "capacity", repo: project });
    navigate({ name: "settings", section: "crew", crewPage: "coverage", repo: project });
    closeSettings({ name: "thread", id: "t-crew" });
    await waitFor(() => expect(window.location.hash).toBe("#/threads/t-crew"));
  });

  it("discards the old Crew return scope on a section change and closes a direct visit safely", async () => {
    window.history.replaceState(null, "", "#/settings/crew?repo=p-site");
    navigate({ name: "settings", section: "crew", crewPage: "areas", repo: "p-site" });
    navigate({ name: "settings", section: "chat" });
    await waitFor(() => expect(window.location.hash).toBe("#/settings/chat"));
    navigate({ name: "settings", section: "crew" });
    closeSettings({ name: "home" });
    await waitFor(() => expect(window.location.hash).toBe("#/"));
  });

  it.each(["change scope", "close"])("honors a section change after Back, %s, and Forward to the previous detail", async (action) => {
    window.history.replaceState(null, "", "#/settings/crew?repo=p-site");
    navigate({ name: "settings", section: "crew", crewPage: "areas", repo: "p-site" });
    window.history.back();
    await waitFor(() => expect(window.location.hash).toBe("#/settings/crew?repo=p-site"));
    if (action === "close") {
      closeSettings({ name: "home" });
      expect(window.location.hash).toBe("#/");
    } else {
      navigate({ name: "settings", section: "crew", repo: "p-app" });
      expect(window.location.hash).toBe("#/settings/crew?repo=p-app");
    }
    window.history.forward();
    await waitFor(() => expect(window.location.hash).toBe("#/settings/crew/areas?repo=p-site"));
    navigate({ name: "settings", section: "appearance" });
    await waitFor(() => expect(window.location.hash).toBe("#/settings/appearance"));
  });

  it("closes a directly opened Crew visit from a detail", async () => {
    window.history.replaceState(null, "", "#/settings/crew?repo=p-site");
    navigate({ name: "settings", section: "crew", crewPage: "areas", repo: "p-site" });
    closeSettings({ name: "home" });
    await waitFor(() => expect(window.location.hash).toBe("#/"));
  });

  it("replaces its own entry when it arrived on its own address, so nothing grows", async () => {
    window.location.replace("#/settings/appearance");
    await settle();
    const length = window.history.length;
    closeSettings({ name: "home" });
    await settle();
    expect(parseRoute(window.location.hash)).toEqual({ name: "home" });
    expect(window.history.length).toBe(length);
  });
});
