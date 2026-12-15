import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { useUi } from "../../product/state/ui";
import { NoProjects } from "./NoProjects";

it("no-projects: draws the empty home with its one clear action and the two other ways in", async () => {
  const user = userEvent.setup();
  render(<NoProjects />);
  expect(screen.getByRole("heading", { name: "Open a project" })).toBeVisible();
  expect(screen.queryByText(/Point Orbyn/)).toBeNull();
  expect(screen.getByRole("button", { name: "Connect provider" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Import history" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Read the app data notice" })).toBeVisible();
  // Each action opens its own add-project view.
  await user.click(screen.getByRole("button", { name: "Open folder" }));
  expect(useUi.getState().palette).toBe("add-project");
  await user.click(screen.getByRole("button", { name: "New project" }));
  expect(useUi.getState().palette).toBe("add-project-new");
  await user.click(screen.getByRole("button", { name: "Clone repository" }));
  expect(useUi.getState().palette).toBe("add-project-url");
});
