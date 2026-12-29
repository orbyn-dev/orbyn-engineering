import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { NeedsList } from "../NeedsYou";
import type { NeedsItem } from "../model";
import { openInboxRow, setupNeedsYouTest } from "./test-support";

const heldItem = (id: string): NeedsItem => ({
  id,
  ref: id,
  title: `Held command ${id}`,
  from: "Builder",
  kind: "approval",
  risk: null,
  cost: null,
  since: null,
  undo: null,
  actions: [
    { key: "approve", label: "Approve", primary: true },
    { key: "deny", label: "Deny" },
  ],
});

describe("Crew Inbox refused Deny focus recovery (UX-546)", () => {
  const ctx = setupNeedsYouTest({ crewPreview: true });

  it.each([false, true])("restores focus to Deny after busy disable blurs to BODY (narrow=%s)", async (narrow) => {
    const user = userEvent.setup();
    const items = [heldItem("h-1"), heldItem("h-2")];
    let busy = false;
    const renderList = () => (
      <NeedsList
        items={items}
        narrow={narrow}
        handlers={{
          act() {
            busy = true;
          },
          off(_item, action) {
            if (action.key === "approve") return "Approve in the desktop app";
            return busy ? "Waiting for the answer" : null;
          },
        }}
      />
    );
    const { rerender } = render(renderList());
    const deny = screen.getByRole<HTMLButtonElement>("button", { name: "Deny: Held command h-1" });
    deny.focus();
    await user.keyboard("{Enter}");
    rerender(renderList());
    expect(deny).toBeDisabled();
    deny.disabled = false;
    deny.blur();
    deny.disabled = true;
    expect(document.activeElement).toBe(document.body);

    // Refusal clears busy without removing the item: focus returns to the same Deny button.
    busy = false;
    rerender(renderList());
    expect(deny).toBeEnabled();
    expect(deny).toHaveFocus();
  });

  it("restores focus on 403 refusal in NeedsYouInbox, respects intentional focus moves, and advances on retry success", async () => {
    const { user, list, row } = await openInboxRow(ctx.mock, "crew-guard", "approval");
    const deny = within(row).getByRole<HTMLButtonElement>("button", { name: /^Deny:/ });
    const baseFetch = vi.mocked(fetch).getMockImplementation()!;
    let finishDeny!: (response: Response) => void;
    vi.mocked(fetch).mockImplementation((input, init) => {
      if (init?.method === "POST" && String(input).includes("/deny")) {
        return new Promise<Response>((resolve) => { finishDeny = resolve; });
      }
      return baseFetch(input, init);
    });

    deny.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(deny).toBeDisabled());
    deny.disabled = false;
    deny.blur();
    deny.disabled = true;
    expect(document.activeElement).toBe(document.body);

    await act(async () => {
      finishDeny(new Response(JSON.stringify({ code: "forbidden", message: "Cannot deny right now." }), { status: 403, headers: { "content-type": "application/json" } }));
    });
    expect(await screen.findByRole("alert")).toHaveTextContent("Cannot deny right now.");
    await waitFor(() => expect(deny).toBeEnabled());
    expect(deny).toHaveFocus();

    // Deliberate navigation away while busy is respected on refusal.
    await user.keyboard("{Enter}");
    await waitFor(() => expect(deny).toBeDisabled());
    const otherButton = screen.getAllByRole<HTMLButtonElement>("button").find((btn) => btn !== deny && !btn.disabled)!;
    otherButton.focus();
    expect(otherButton).toHaveFocus();
    await act(async () => {
      finishDeny(new Response(JSON.stringify({ code: "forbidden", message: "Still refused." }), { status: 403, headers: { "content-type": "application/json" } }));
    });
    await waitFor(() => expect(deny).toBeEnabled());
    expect(otherButton).toHaveFocus();

    // Retry success removes the row and advances focus inside the inbox list.
    vi.mocked(fetch).mockImplementation(baseFetch);
    await user.click(deny);
    await waitFor(() => expect(within(list).queryByRole("button", { name: deny.getAttribute("aria-label")! })).toBeNull());
    expect(list.contains(document.activeElement)).toBe(true);
  });
});
