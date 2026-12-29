import userEvent from "@testing-library/user-event";
import { render, screen, waitFor } from "@testing-library/react";
import { expect, it } from "vitest";
import type { EngineStatus, Project } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { preferenceWrites } from "../rows/preferenceWrites.test-support";
import { GeneralSection } from "./GeneralSection";
import { WelcomeStepsRows } from "./WelcomeStepsRows";

it("streamlines General to Notifications and App & power and omits removed and moved controls", async () => {
  installMockFetch();
  render(<GeneralSection />);
  expect(screen.getByRole("heading", { level: 2, name: "Notifications" })).toBeVisible();
  expect(await screen.findByRole("heading", { level: 2, name: "App & power" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "In-app toasts" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Scheduled run alerts" })).toBeVisible();
  expect(await screen.findByRole("switch", { name: "Terminal agents waiting for you" })).toBeVisible();
  expect(screen.queryByRole("heading", { level: 2, name: "Language & startup" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Launch at login" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Language" })).toBeNull();
  expect(screen.getByRole("heading", { level: 2, name: "Composer & reading (this device)" })).toBeVisible();
  for (const removed of [
    "New threads start in",
    "Base directory",
    "Check providers for updates",
    "Prefer saved logins",
    "Poll pull requests in the background",
    "Crew turn budget",
    "Unpin confirmation",
    "Archive confirmation",
    "Delete confirmation",
    "Project grouping",
    "Project order",
    "Thread order",
    "Working section",
    "Details tab rows",
    "Git fetch interval",
    "Provider health interval",
    "Quiet time before it counts as waiting",
  ]) {
    expect(screen.queryByText(removed), removed).toBeNull();
  }
});

it("hides WelcomeStepsRows once every onboarding step is finished", () => {
  const engine = { id: "claude", name: "Claude", installed: true, auth: "logged_in" } as unknown as EngineStatus;
  const project = { id: "p1", name: "app", path: "/Users/dev/app", scratch: false, trusted: true } as unknown as Project;
  useWorkspace.setState({ engines: { data: [engine], error: null, loading: false }, projects: { data: [project], error: null, loading: false } });
  useUi.getState().setPrefs({ welcomeDone: true, welcomeHistoryDone: true });
  const { container } = render(<WelcomeStepsRows />);
  expect(container).toBeEmptyDOMElement();
});

it("renders only the actionable Welcome steps row without a Finished steps row when steps remain", () => {
  const engine = { id: "claude", name: "Claude", installed: true, auth: "logged_in" } as unknown as EngineStatus;
  useWorkspace.setState({ engines: { data: [engine], error: null, loading: false }, projects: { data: [], error: null, loading: false } });
  useUi.getState().setPrefs({ welcomeDone: true, welcomeHistoryDone: false });
  render(<WelcomeStepsRows />);
  expect(screen.getByText("Welcome steps")).toBeVisible();
  expect(screen.getByRole("button", { name: "Continue where I left off" })).toBeVisible();
  expect(screen.queryByText("Finished steps")).toBeNull();
});

it("limits a project group to thread preferences while App & power still edits the device", async () => {
  const mock = installMockFetch();
  mock.groupProjects(["p-app", "p-site"]);
  const group = "mock:group:p-app+p-site";
  const previous = window.location.hash;
  window.location.hash = `#/settings/general?project=${encodeURIComponent(group)}`;
  const user = userEvent.setup();
  const view = render(<GeneralSection />);
  try {
    await user.click(await screen.findByRole("switch", { name: "Name new threads automatically" }));
    await waitFor(() => expect(preferenceWrites()[0]).toMatchObject({
      scope: { selection: { kind: "project_group", group_key: group } },
      edits: { auto_thread_titles: { op: "set", value: false } },
    }));
    await user.click(await screen.findByRole("switch", { name: "Keep the computer awake during runs" }));
    await waitFor(() => expect(preferenceWrites()[1]?.edits).toHaveProperty("keep_awake_during_runs"));
    expect(preferenceWrites()[1]?.scope).toEqual({});
  } finally {
    view.unmount();
    window.location.hash = previous;
  }
});
