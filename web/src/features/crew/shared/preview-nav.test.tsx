import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { useCrewHref } from "./nav";
import { PreviewNav } from "./preview-nav";

function PreviewLinks() {
  const href = useCrewHref();
  return (
    <>
      <a href={href({ page: "capacity" })}>Capacity</a>
      <a href={href({ page: "escape", id: "esc-1" })}>Escape</a>
    </>
  );
}

it("maps active Crew places to preview frame hashes", () => {
  render(<PreviewNav><PreviewLinks /></PreviewNav>);
  expect(screen.getByRole("link", { name: "Capacity" })).toHaveAttribute("href", "#/preview/crew/capacity-live-settings");
  expect(screen.getByRole("link", { name: "Escape" })).toHaveAttribute("href", "#/preview/crew/escape-detail?id=esc-1");
});
