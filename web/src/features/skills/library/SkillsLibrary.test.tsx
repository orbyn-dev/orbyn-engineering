import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { updateStatus, workspaceStatus } from "../../../../mock/fixtures/workspace";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { Library, SkillsLibraryPanel } from "./SkillsLibrary";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ offline: false });
});
afterEach(() => useWorkspace.setState({
  updates: { data: null, error: null, loading: false },
  managed: { data: null, error: null, loading: false },
  updateRun: null,
}));

it("keeps Roll back enabled when behind is 0 and disables it when dirty or runs are active", () => {
  const library = { ...workspaceStatus([]).library!, behind: 0, dirty: false, previous_revision: "51fa2230" };
  const status = updateStatus(0);
  status.library.blocked_reason = "The library is up to date.";
  useWorkspace.setState({ updates: { data: status, error: null, loading: false } });
  const { rerender } = render(<Library library={library} />);
  expect(screen.getByRole("button", { name: "Review update" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Roll back" })).toBeEnabled();
  expect(screen.getByText("The library is up to date.")).toBeInTheDocument();

  useWorkspace.setState({ updates: { data: { ...status, library: { ...status.library, blocked_reason: "Finish or stop active runs first." } }, error: null, loading: false } });
  rerender(<Library library={library} />);
  expect(screen.getByRole("button", { name: "Roll back" })).toBeDisabled();
  rerender(<Library library={{ ...library, dirty: true }} />);
  expect(screen.getByRole("button", { name: "Roll back" })).toBeDisabled();
});

it("checks a clone for updates through the service", async () => {
  const library = workspaceStatus([]).library!;
  useWorkspace.setState({ updates: { data: updateStatus(2), error: null, loading: false } });
  const before = mock.updates.checked_at;
  const user = userEvent.setup();
  render(<Library library={library} />);
  await user.click(screen.getByRole("button", { name: "Check for updates" }));
  await waitFor(() => expect(mock.updates.checked_at).not.toBe(before));
});

it("reports a failed check beside the button with Retry", async () => {
  const library = workspaceStatus([]).library!;
  useWorkspace.setState({ updates: { data: updateStatus(2), error: null, loading: false } });
  mock.fail("/api/updates/check", 1, 500, "internal", "The update server didn’t answer.");
  const user = userEvent.setup();
  render(<Library library={library} />);
  await user.click(screen.getByRole("button", { name: "Check for updates" }));
  const banner = await screen.findByRole("alert");
  expect(banner).toHaveTextContent("Couldn’t check for updates. The update server didn’t answer.");
  expect(screen.getByRole("button", { name: "Retry" })).toBeEnabled();
});

it("ignores the app-only no-channel notice but shows a real Library error after checking", async () => {
  const library = workspaceStatus([]).library!;
  const base = updateStatus(2);
  useWorkspace.setState({
    updates: {
      data: {
        ...base,
        error: "This build has no update channel.",
        app: { ...base.app, unconfigured: true, blocked_reason: "This build has no update channel." },
      },
      error: null,
      loading: false,
    },
  });
  mock.patchUpdates({
    error: "Library: The library remote couldn't be reached.",
    app: { ...mock.updates.app, unconfigured: true, can_apply: false, blocked_reason: "This build has no update channel." },
  });
  const user = userEvent.setup();
  render(<Library library={library} />);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Check for updates" }));
  const banner = await screen.findByRole("alert");
  expect(banner).toHaveTextContent(
    "Couldn’t check for updates. Library: The library remote couldn't be reached.",
  );
  expect(screen.getByRole("button", { name: "Retry" })).toBeEnabled();
});

it("keeps an unrelated failed check out of the snapshot banner", () => {
  const library = { ...workspaceStatus([]).library!, snapshot: true };
  const base = updateStatus(0);
  useWorkspace.setState({
    updates: {
      data: { ...base, error: "App: The update server didn’t answer." },
      error: null,
      loading: false,
    },
  });
  const { rerender } = render(<Library library={library} />);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  expect(screen.getByRole("button", { name: "Check for updates" })).toBeEnabled();
  rerender(
    <Library
      library={{ ...library, snapshot_error: "The library remote couldn't be reached." }}
    />,
  );
  expect(screen.getByRole("alert")).toHaveTextContent(
    "Couldn’t upgrade the bundled library. The library remote couldn't be reached.",
  );
  expect(screen.queryByText(/App: The update server/)).toBeNull();
});

it("shows the bundled snapshot status and retries its failed upgrade", async () => {
  const library = {
    ...workspaceStatus([]).library!,
    snapshot: true,
    snapshot_error: "The library remote couldn't be reached.",
  };
  useWorkspace.setState({ updates: { data: updateStatus(0), error: null, loading: false } });
  const user = userEvent.setup();
  render(<Library library={library} />);
  expect(screen.getByText(/bundled snapshot/i)).toBeVisible();
  const banner = screen.getByRole("alert");
  expect(banner).toHaveTextContent("Couldn’t upgrade the bundled library. The library remote couldn't be reached.");
  expect(screen.getByRole("button", { name: "Check for updates" })).toBeEnabled();
  await user.click(screen.getByRole("button", { name: "Retry" }));
  await waitFor(() => expect(wireWrites()).toContainEqual({ method: "POST", path: "/api/workspace/setup", body: {} }));
});

it("offers a download for an empty snapshot without displaying a fake revision", async () => {
  const library = { ...workspaceStatus([]).library!, snapshot: true, revision: "unbundled", behind: 0, previous_revision: null };
  const user = userEvent.setup();
  mock.patchWorkspace({ library });
  await useWorkspace.getState().refreshManaged({ force: true });
  function ManagedLibrary() {
    const current = useWorkspace((state) => state.managed.data?.library);
    return current ? <Library library={current} /> : null;
  }
  mock.fail("/api/workspace/setup", 1, 500, "internal", "The remote is unavailable.");
  render(<ManagedLibrary />);
  expect(screen.getByText(library.path)).toBeVisible();
  expect(screen.getByText("Status")).toBeVisible();
  expect(screen.queryByText(/^(Branch|Remote|Changes|Revision)$/)).toBeNull();
  expect(screen.getAllByRole("button")).toHaveLength(1);
  expect(screen.getByText("Not installed")).toBeVisible();
  expect(screen.queryByText(/unbundle/i)).toBeNull();
  await user.click(screen.getByRole("button", { name: "Download library" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t download the skill library. The remote is unavailable.");
  expect(screen.getAllByRole("button")).toHaveLength(1);
  await user.click(screen.getByRole("button", { name: "Retry" }));
  const installed = workspaceStatus([]).library!;
  await waitFor(() => expect(screen.getByRole("button", { name: "Check for updates" })).toBeEnabled());
  expect(useWorkspace.getState().managed).toMatchObject({
    loading: false, error: null, data: { configured: true, library: { revision: installed.revision } },
  });
  expect(screen.getByText(installed.revision.slice(0, 8))).toBeVisible();
  expect(screen.getByText("Branch")).toBeVisible();
  expect(screen.queryByText("Not installed")).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(wireWrites().filter((write) => write.path === "/api/workspace/setup")).toHaveLength(2);
});

it("preserves actionable updates and rollback or local changes on an unbundled snapshot", () => {
  const library = { ...workspaceStatus([]).library!, snapshot: true, revision: "unbundled" };
  const { rerender } = render(<Library library={library} />);
  expect(screen.getByRole("button", { name: "Review update" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Roll back" })).toBeEnabled();
  rerender(<Library library={{ ...library, dirty: true, dirty_files: ["skills/example"] }} />);
  expect(screen.getByText("1 modified file")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Review update" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Roll back" })).toBeNull();
});

it("renders one warning banner without Windows Developer Mode advice inside SkillsLibraryPanel when native_skills is false and problem is set", async () => {
  mock.patchWorkspace({
    library: {
      ...mock.workspace.library!,
      native_skills: false,
      problem:
        "Skill links did not materialize, so engines use the MCP skill route. On Windows, enable Developer Mode and set core.symlinks to true, then clone again.",
    },
  });
  await useWorkspace.getState().refreshManaged();
  const user = userEvent.setup();
  const { container } = render(<SkillsLibraryPanel />);
  const toggle = screen.getByRole("button", { name: "Skills library" });
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  await user.click(toggle);
  expect(toggle).toHaveAttribute("aria-expanded", "true");
  expect(await screen.findByText("Skill links did not materialize, so engines use the MCP skill route.")).toBeVisible();
  expect(container.querySelectorAll(".banner.banner-warn")).toHaveLength(1);
  expect(screen.queryByText(/Developer Mode/i)).toBeNull();
  expect(screen.queryByText(/fallback route/i)).toBeNull();
});
