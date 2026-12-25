import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { PanelEmpty } from "./PanelEmpty";

it("explorer-non-git: says Not a Git repository and offers Open Terminal for a folder outside Git", () => {
  render(<PanelEmpty onOpen={() => undefined} gitless />);
  expect(screen.getByRole("heading", { name: "Not a Git repository" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Open Terminal" })).toBeEnabled();
});

it("offers one concise Open Changes action for a repository", () => {
  render(<PanelEmpty onOpen={() => undefined} />);
  expect(screen.getByRole("heading", { name: "No open tabs" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Open Changes" })).toBeEnabled();
  expect(screen.queryByText("Not a Git repository")).toBeNull();
});
