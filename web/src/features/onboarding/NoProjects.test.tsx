import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { useUi } from "../../product/state/ui";
import { NoProjects } from "./NoProjects";

it("no-projects: draws the empty home with its one clear action, <=6 word copy, and no recent projects claim", async () => {
  const user = userEvent.setup();
  const { container } = render(<NoProjects />);
  expect(screen.getByRole("heading", { level: 1, name: "Open a project" })).toBeVisible();
  const lede = container.querySelector(".no-projects > p");
  expect(lede?.textContent?.trim().split(/\s+/).length ?? 0).toBeLessThanOrEqual(6);
  expect(container.textContent).not.toMatch(/recent project/i);
  expect(screen.queryByRole("navigation", { name: "Recent projects" })).toBeNull();
  expect(screen.queryByText(/Point Orbyn/)).toBeNull();
  expect(screen.getByRole("button", { name: "Connect provider" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Import history" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Read the app data notice" })).toBeNull();
  // Each action opens its own add-project view.
  await user.click(screen.getByRole("button", { name: "Open folder" }));
  expect(useUi.getState().palette).toBe("add-project");
  await user.click(screen.getByRole("button", { name: "New project" }));
  expect(useUi.getState().palette).toBe("add-project-new");
  await user.click(screen.getByRole("button", { name: "Clone repository" }));
  expect(useUi.getState().palette).toBe("add-project-url");
});
