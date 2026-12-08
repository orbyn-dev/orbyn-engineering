import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { AdvancedGroup } from "./AdvancedGroup";

it("is collapsed by default while keeping descendants mounted in the DOM", () => {
  render(
    <AdvancedGroup id="test-adv" summary="Extra tuning">
      <div id="nested-row">Hidden setting</div>
    </AdvancedGroup>,
  );

  const toggle = screen.getByRole("button", { name: "Advanced" });
  expect(toggle).toHaveAccessibleName("Advanced");
  expect(toggle).toHaveAccessibleDescription("Extra tuning");
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  expect(screen.getByText("Extra tuning")).toBeVisible();

  const child = document.getElementById("nested-row");
  expect(child).not.toBeNull();
  expect(child).not.toBeVisible();
  expect(child?.closest(".set-adv-body")).toHaveAttribute("hidden");
});

it("opens and closes when its toggle button is clicked", async () => {
  const user = userEvent.setup();
  render(
    <AdvancedGroup>
      <div id="nested-row">Hidden setting</div>
    </AdvancedGroup>,
  );

  const toggle = screen.getByRole("button", { name: "Advanced" });
  const child = screen.getByText("Hidden setting");

  await user.click(toggle);
  expect(toggle).toHaveAttribute("aria-expanded", "true");
  expect(child).toBeVisible();
  expect(child.closest(".set-adv-body")).not.toHaveAttribute("hidden");

  await user.click(toggle);
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  expect(child).not.toBeVisible();
  expect(child.closest(".set-adv-body")).toHaveAttribute("hidden");
});

it("opens when a bubbling reveal-setting event is dispatched from a descendant", () => {
  render(
    <AdvancedGroup>
      <div id="nested-row">Revealed setting</div>
    </AdvancedGroup>,
  );

  const toggle = screen.getByRole("button", { name: "Advanced" });
  const child = document.getElementById("nested-row") as HTMLElement;
  expect(toggle).toHaveAttribute("aria-expanded", "false");

  act(() => {
    child.dispatchEvent(new Event("reveal-setting", { bubbles: true }));
  });

  expect(toggle).toHaveAttribute("aria-expanded", "true");
  expect(child).toBeVisible();
  expect(child.closest(".set-adv-body")).not.toHaveAttribute("hidden");
});
