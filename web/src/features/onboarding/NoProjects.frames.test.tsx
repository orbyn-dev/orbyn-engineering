import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { useUi } from "../../product/state/ui";
import { NoProjects } from "./NoProjects";

it("no-projects: draws the empty home with its one clear action and the two other ways in", async () => {
  const user = userEvent.setup();
  render(<NoProjects />);
  expect(screen.getByRole("heading", { name: "Add your first project" })).toBeVisible();
  expect(screen.getByText("Point Orbyn at a folder with code. Agents work in it in place.")).toBeVisible();
  const buttons = screen.getAllByRole("button").map((button) => button.textContent);
  expect(buttons).toEqual(["New project", "Clone a repository", "Add a folder"]);
  // Each action opens its own add-project view.
  await user.click(screen.getByRole("button", { name: "Add a folder" }));
  expect(useUi.getState().palette).toBe("add-project");
  await user.click(screen.getByRole("button", { name: "New project" }));
  expect(useUi.getState().palette).toBe("add-project-new");
  await user.click(screen.getByRole("button", { name: "Clone a repository" }));
  expect(useUi.getState().palette).toBe("add-project-url");
});
