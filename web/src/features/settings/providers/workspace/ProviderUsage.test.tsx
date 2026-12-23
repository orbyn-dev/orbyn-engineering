import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { ProvidersSection } from "../Providers";

/** Settings → Providers detail header links to Usage instead of repeating a per-provider Usage tab. */
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  mock.reset("limits");
  await useWorkspace.getState().refreshEngines();
});

describe("provider usage header link", () => {
  it("shows a compact View usage & limits link to #/usage and removes the redundant Usage tab", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    const table = await screen.findByRole("table", { name: "Providers" });
    await user.click(within(table).getByRole("button", { name: "Open Codex" }));

    const link = await screen.findByRole("link", { name: /View usage & limits/ });
    expect(link).toBeVisible();
    expect(link).toHaveAttribute("href", "#/usage");
    expect(screen.queryByRole("tab", { name: "Usage" })).toBeNull();
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual([
      "Account & Connection",
      "Models",
      "Advanced",
    ]);
  });

  it("keeps limited adapters on 2 tabs with the View usage & limits link", async () => {
    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    const table = await screen.findByRole("table", { name: "Providers" });
    await user.click(within(table).getByRole("button", { name: "Open Custom adapter" }));

    const link = await screen.findByRole("link", { name: /View usage & limits/ });
    expect(link).toHaveAttribute("href", "#/usage");
    expect(screen.queryByRole("tab", { name: "Usage" })).toBeNull();
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual([
      "Account & Connection",
      "Advanced",
    ]);
  });
});
