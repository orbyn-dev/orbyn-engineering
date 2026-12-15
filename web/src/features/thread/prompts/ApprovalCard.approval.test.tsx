import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { Approval } from "../../../api/types";
import { ApprovalCard } from "./ApprovalCard";

const base: Approval = {
  id: "frame-a1",
  thread_id: "frame-approval-thread",
  run_id: "frame-run",
  kind: "command",
  summary: "Push the fix so CI runs on it",
  detail: { command: "git push origin fix/login", url: "github.com" },
  state: "pending",
  decided_by: null,
  decided_at: null,
  via: null,
  created_at: "2026-10-31T10:00:00Z",
};

describe("approval frames", () => {
  it("approval: draws the command, the Why and Reaches lines and the four actions in order", () => {
    render(<ApprovalCard approval={base} />);
    expect(screen.getByText("Needs you · command")).toBeInTheDocument();
    expect(screen.getByText("Waiting for approval")).toBeInTheDocument();
    expect(screen.getByText("git push origin fix/login").tagName).toBe("CODE");
    expect(screen.getByText("Why").nextElementSibling).toHaveTextContent("Push the fix so CI runs on it");
    expect(screen.getByText("Reaches").nextElementSibling).toHaveTextContent("github.com");
    const line = screen.getByRole("button", { name: "Allow" }).parentElement!;
    expect([...line.querySelectorAll("button")].map((button) => button.textContent)).toEqual([
      "More",
      "Always allow this command",
      "Deny",
      "Allow",
    ]);
  });

  it("approval: More holds one item, Cancel, and Always allow asks once more for every project", async () => {
    const user = userEvent.setup();
    render(<ApprovalCard approval={{ ...base, id: "frame-a2" }} />);
    await user.click(screen.getByRole("button", { name: "More" }));
    const menu = await screen.findByRole("menu", { name: "More approval options" });
    expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Cancel"]);
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "Always allow this command" }));
    const dialog = await screen.findByRole("dialog", { name: "Always allow git push origin fix/login?" });
    expect(dialog).toHaveTextContent("Applies in every project.");
  });

  it("approval: shows a folder as Runs in when the approval names one", () => {
    render(<ApprovalCard approval={{ ...base, id: "frame-a3", detail: { command: "npm test", cwd: "orbyn-engineering-wt/login" }, summary: "Run the tests" }} />);
    expect(screen.getByText("Runs in").nextElementSibling).toHaveTextContent("orbyn-engineering-wt/login");
    expect(screen.queryByText("Reaches")).toBeNull();
  });
});
