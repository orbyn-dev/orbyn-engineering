import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { installMockFetch } from "../../../test-support";
import { wire, wireWrites } from "../../../wire.test-support";
import { useWorkspace } from "../../../product/state/workspace";
import { HistoryImport } from "./HistoryImport";

beforeEach(() => {
  installMockFetch();
});

// The mock service finds three Claude sessions: two in a trusted project, one in a folder Orbyn does not track.

it("scans only when asked and offers import only for trusted projects", async () => {
  const user = userEvent.setup();
  render(<HistoryImport />);
  expect(wire()).toEqual([]);
  await user.click(screen.getByRole("button", { name: "Find conversations" }));
  expect(await screen.findByText("Fix login redirect")).toBeInTheDocument();
  expect(screen.getAllByRole("button", { name: /^Import / })).toHaveLength(2);
  expect(screen.getAllByRole("button", { name: /^Add folder for / })).toHaveLength(1);
  expect(screen.queryByRole("button", { name: /^Open / })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Import Fix login redirect" }));
  await waitFor(() => expect(window.location.hash).toMatch(/^#\/threads\/t-\d+$/));
  expect(wireWrites()).toContainEqual({ method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h1" } });
  // A session that already became a thread opens it rather than importing it again.
  await user.click(screen.getByRole("button", { name: "Scan again" }));
  expect(await screen.findByRole("button", { name: "Open Fix login redirect" })).toBeInTheDocument();
  expect(screen.getAllByRole("button", { name: /^Import / })).toHaveLength(1);
});

it("adds a session's folder as a project, which then needs trust", async () => {
  const user = userEvent.setup();
  render(<HistoryImport />);
  await user.click(screen.getByRole("button", { name: "Find conversations" }));
  await user.click(await screen.findByRole("button", { name: /^Add folder for / }));
  expect(await screen.findByRole("button", { name: /^Trust folder for / })).toBeVisible();
  expect(wireWrites()).toContainEqual({ method: "POST", path: "/api/projects/add", body: { path: "/Users/dev/code/vendor-sdk" } });
  expect(screen.queryByRole("button", { name: /^Add folder for / })).toBeNull();
  await user.click(screen.getByRole("button", { name: /^Trust folder for / }));
  expect(window.location.hash).toMatch(/^#\/trust\/p-\d+$/);
});

it.each(["closed", "navigated"])("finishes an import once without redirecting a %s view", async (state) => {
  const user = userEvent.setup();
  const { refreshAll } = useWorkspace.getState();
  const previous = window.location.hash;
  let release!: () => void;
  const refresh = vi.fn(() => new Promise<void>((resolve) => { release = resolve; }));
  useWorkspace.setState({ refreshAll: refresh });
  try {
    const view = render(<HistoryImport />);
    await user.click(screen.getByRole("button", { name: "Find conversations" }));
    await user.click(await screen.findByRole("button", { name: "Import Fix login redirect" }));
    await waitFor(() => expect(refresh).toHaveBeenCalledOnce());
    if (state === "closed") view.unmount();
    else window.location.hash = "#/threads/another";
    const current = window.location.hash;
    await act(async () => { release(); });
    expect(window.location.hash).toBe(current);
    if (state !== "closed") view.unmount();

    render(<HistoryImport />);
    await user.click(screen.getByRole("button", { name: "Find conversations" }));
    expect(await screen.findByRole("button", { name: "Open Fix login redirect" })).toBeVisible();
    expect(wireWrites().filter((call) => call.path === "/api/history/import")).toHaveLength(1);
  } finally {
    useWorkspace.setState({ refreshAll });
    window.location.hash = previous;
  }
});
