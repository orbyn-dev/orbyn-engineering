// The approval frames of the Engineer designs (tc-denied, tc-phone-needs-you): the card the thread draws for a command the
// access mode will not run on its own. The left bar's Approval word and the header's Waiting for you chip belong to other
// components; touch-target sizes are CSS and need a real browser.
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { Approval } from "../../api/types";
import { ApprovalCard } from "./ApprovalCard";

const pushApproval = (id: string): Approval => ({
  id,
  thread_id: `thread-${id}`,
  run_id: `run-${id}`,
  kind: "command",
  summary: "Push the fix so CI runs on it",
  detail: { command: "git push origin fix/login", url: "github.com", cwd: "~/orbyn-engineering" },
  state: "pending",
  decided_by: null,
  decided_at: null,
  via: null,
  created_at: "2026-10-31T10:00:00Z",
});

describe("the approval frames", () => {
  it("tc-denied: a command the mode will not run waits as a card: Needs you · command, Waiting for approval, the command, Why, Reaches, Runs in, then More, Always allow this command, Deny and Allow", async () => {
    render(<ApprovalCard approval={pushApproval("tc-denied-1")} />);
    const card = screen.getByRole("article", { name: "Push the fix so CI runs on it" });
    expect(card).toHaveTextContent("Needs you · command");
    expect(card).toHaveTextContent("Waiting for approval");
    expect(card.querySelector(".approval-target code")).toHaveTextContent("git push origin fix/login");
    expect(card.querySelector(".approval-target svg")).not.toBeNull();
    const facts = [...card.querySelectorAll(".approval-kv")].map((row) => [row.querySelector("span")?.textContent, row.querySelector("b")?.textContent]);
    expect(facts).toEqual([
      ["Why", "Push the fix so CI runs on it"],
      ["Reaches", "github.com"],
      ["Runs in", "~/orbyn-engineering"],
    ]);
    const buttons = within(card).getAllByRole("button");
    expect(buttons.map((button) => button.textContent)).toEqual(["More", "Always allow this command", "Deny", "Allow"]);
    expect(buttons[3]).toHaveClass("approval-primary");
    // More holds one item, Cancel.
    await userEvent.click(within(card).getByRole("button", { name: "More" }));
    const menu = await screen.findByRole("menu", { name: "More approval options" });
    expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Cancel"]);
  });

  it("tc-phone-needs-you: on a phone the same inline card is drawn, with More, Always allow this command, Deny and Allow in one row and no sheet", () => {
    render(<ApprovalCard approval={pushApproval("tc-phone-needs-you-1")} />);
    const card = screen.getByRole("article", { name: "Push the fix so CI runs on it" });
    const row = card.querySelector(".approval-line")!;
    expect([...row.querySelectorAll("button")].map((button) => button.textContent)).toEqual(["More", "Always allow this command", "Deny", "Allow"]);
    expect(within(card).getByRole("button", { name: "Allow" })).toHaveClass("approval-primary");
    expect(card).toHaveTextContent("Needs you · command");
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});
