import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";
import { updateStatus } from "../../../../../mock/fixtures/workspace";
import { useWorkspace } from "../../../../product/state/workspace";
import { UpdatePill } from "../Updates";

afterEach(() => useWorkspace.setState({
  updates: { data: null, error: null, loading: false },
  updateRun: null,
}));

it("dismisses a failed update pill and clears its run", async () => {
  const base = updateStatus(0);
  useWorkspace.setState({
    updates: {
      data: {
        ...base,
        engines: [],
        library: { ...base.library, behind: 0, incoming: [] },
        app: { ...base.app, latest: null, can_apply: false },
      },
      error: null,
      loading: false,
    },
    updateRun: { running: false, steps: [{ target: "library", label: "Skills library", state: "failed", error: "boom" }], error: null },
  });
  const user = userEvent.setup();
  render(<UpdatePill />);
  expect(screen.getByRole("button", { name: "Update failed" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Dismiss update failure" }));
  expect(screen.queryByRole("button", { name: "Update failed" })).toBeNull();
  expect(useWorkspace.getState().updateRun).toBeNull();
});