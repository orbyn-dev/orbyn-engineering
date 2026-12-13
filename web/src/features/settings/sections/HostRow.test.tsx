import { render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { HostRow } from "./HostRow";

it("distinguishes setup errors from connection failures and keeps the signed-in identity visible", () => {
  const row = { off: false, busy: false, offline: false, onTurn: vi.fn(), onRescan: vi.fn() };
  const azure = { id: "azure", name: "Azure DevOps", enabled: true, program: "az", installed: true, version: null,
    problem: "Install the Azure DevOps extension with az extension add --name azure-devops.", accounts: [], signed_in: false };
  const view = render(<HostRow {...row} forge={azure} />);
  expect(screen.getByText("Setup required")).toBeVisible();
  expect(screen.getByText(/az extension add/)).toBeVisible();
  view.rerender(<HostRow {...row} forge={{ ...azure, id: "forgejo", name: "Forgejo", signed_in: true, program: "tea",
    problem: null, accounts: ["ada @ https://code.example.org"] }} />);
  expect(screen.getByText(/ada @ https:/)).toBeVisible();
  expect(screen.getByText(/Install gt 2/)).toBeVisible();
  expect(screen.getByText("Signed in")).toBeVisible();
});
