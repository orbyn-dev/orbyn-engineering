import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppConsentGrant, ComputerHistoryEntry } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { ComputerHistorySection } from "./ComputerHistorySection";

describe("ComputerHistorySection app filter long app names (UX-694)", () => {
  beforeEach(() => {
    useUi.setState(useUi.getInitialState(), true);
  });

  it("keeps long matching-prefix app names with distinct endings visible, accessible, and selectable by pointer and keyboard", async () => {
    const longPrefix = "Enterprise Shared Workspace Notes Desktop Client";
    const eastApp = `${longPrefix} East`;
    const westApp = `${longPrefix} West`;

    const grants: AppConsentGrant[] = [
      {
        app_id: "com.example.notes.east",
        bundle_or_aumid: "com.example.notes.east",
        display_name: eastApp,
        decision: "always_allow",
        updated_at: "2026-12-16T10:20:00Z",
      },
      {
        app_id: "com.example.notes.west",
        bundle_or_aumid: "com.example.notes.west",
        display_name: westApp,
        decision: "allow_once",
        updated_at: "2026-12-16T10:19:00Z",
      },
    ];

    const history: ComputerHistoryEntry[] = [
      {
        id: "ch-east",
        timestamp: "2026-12-16T10:20:00Z",
        actor: "agent",
        app_id: "com.example.notes.east",
        action: "desktop.click",
        target: "East · Save draft",
        decision: "always_allow",
        thread_id: "t-east",
      },
      {
        id: "ch-west",
        timestamp: "2026-12-16T10:18:00Z",
        actor: "agent",
        app_id: "com.example.notes.west",
        action: "desktop.click",
        target: "West · Publish note",
        decision: "allow_once",
        thread_id: "t-west",
      },
    ];

    const user = userEvent.setup();
    render(
      <ComputerHistorySection
        grants={grants}
        history={history}
        savingIds={{}}
        onReloadHistory={vi.fn(async () => {})}
        onRevokeGrant={vi.fn(async () => true)}
      />,
    );

    const historySection = screen.getByRole("region", { name: "Computer History" });
    expect(within(historySection).getByText("East · Save draft")).toBeVisible();
    expect(within(historySection).getByText("West · Publish note")).toBeVisible();

    const filterTrigger = within(historySection).getByRole("button", { name: "Filter history by app" });

    // Open via pointer: both full distinct labels remain accessible and unclipped in the option list.
    await user.click(filterTrigger);
    const listbox = screen.getByRole("listbox", { name: "Filter history by app" });
    const eastOption = within(listbox).getByRole("option", { name: eastApp });
    const westOption = within(listbox).getByRole("option", { name: westApp });
    expect(eastOption.querySelector(".native-select-option-label")?.textContent).toBe(eastApp);
    expect(westOption.querySelector(".native-select-option-label")?.textContent).toBe(westApp);

    // Select East via pointer click.
    await user.click(eastOption);
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(filterTrigger).toHaveTextContent(eastApp);
    expect(within(historySection).getByText("East · Save draft")).toBeVisible();
    expect(within(historySection).queryByText("West · Publish note")).toBeNull();

    // Reopen via keyboard and select West with ArrowDown + Enter.
    filterTrigger.focus();
    await user.keyboard("{ArrowDown}");
    const reopenedListbox = screen.getByRole("listbox", { name: "Filter history by app" });
    expect(within(reopenedListbox).getByRole("option", { name: eastApp })).toBeVisible();
    expect(within(reopenedListbox).getByRole("option", { name: westApp })).toBeVisible();
    await user.keyboard("{ArrowDown}{ArrowDown}{Enter}");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(filterTrigger).toHaveTextContent(westApp);
    expect(filterTrigger).toHaveFocus();
    expect(within(historySection).getByText("West · Publish note")).toBeVisible();
    expect(within(historySection).queryByText("East · Save draft")).toBeNull();

    // Verify option label CSS wraps instead of truncating with ellipsis.
    const nativeCss = readFileSync(resolve(__dirname, "../../../ui/native/native.css"), "utf8");
    expect(nativeCss).toMatch(
      /\.native-select-option-label\s*\{[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*anywhere;/s,
    );
    expect(nativeCss).not.toMatch(/\.native-select-option-label\s*\{[^}]*white-space:\s*nowrap;/s);
    expect(nativeCss).not.toMatch(/\.native-select-option-label\s*\{[^}]*text-overflow:\s*ellipsis;/s);
  });
});
