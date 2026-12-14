import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { QueuedMessage } from "../../api/types";
import { QueuedMessages } from "./QueuedMessages";
import { SubagentChips } from "./SubagentBar";

afterEach(() => vi.restoreAllMocks());

const queued = (id: string, prompt: string): QueuedMessage => ({
  id,
  thread_id: "frame-subagents-thread",
  prompt,
  attachment_ids: [],
  held: false,
  created_at: "",
});

it("subagents: draws one chip per subagent with its name and status word, and queued rows with their four actions", () => {
  vi.spyOn(api, "removeQueued").mockResolvedValue(undefined as never);
  render(
    <>
      <SubagentChips
        agents={[
          { id: "s1", tool: "Subagent", status: "running", agentPath: "Explore" },
          { id: "s2", tool: "Subagent", status: "running", agentPath: "Test runner" },
          { id: "s3", tool: "Subagent", status: "completed", agentPath: "Review" },
        ]}
      />
      <QueuedMessages
        threadId="frame-subagents-thread"
        running
        canSteer
        items={[queued("q1", "Also check the signup redirect"), queued("q2", "Use the same rule for the OAuth callback")]}
        onChange={() => undefined}
        onEdit={() => undefined}
      />
    </>,
  );
  const chips = within(screen.getByRole("list", { name: "Subagents" })).getAllByRole("listitem");
  expect(chips.map((chip) => [...chip.querySelectorAll("span")].map((part) => part.textContent).join(" "))).toEqual(["Explore running", "Test runner running", "Review completed"]);
  expect(chips.map((chip) => chip.getAttribute("data-state"))).toEqual(["running", "running", "done"]);
  const queue = screen.getByLabelText("Queued messages");
  expect(within(queue).getByText("Queued · sends when this turn ends")).toBeVisible();
  for (const prompt of ["Also check the signup redirect", "Use the same rule for the OAuth callback"]) {
    expect(within(queue).getByText(prompt)).toBeVisible();
    for (const verb of ["Add to the running turn", "Edit", "Send now", "Remove"]) {
      expect(within(queue).getByRole("button", { name: `${verb}: ${prompt}` })).toBeEnabled();
    }
  }
});

it("subagents: shows subagent model/effort on chips and toggles inspectable details on click", async () => {
  const user = userEvent.setup();
  render(
    <SubagentChips
      agents={[
        {
          id: "s1",
          tool: "Agent",
          status: "running",
          agentPath: "Explore",
          model: "Haiku 4.5",
          effort: "low",
          toolCount: 4,
          recentTools: ["Read", "Grep"],
          recentText: "Scanning redirect handlers",
          transcriptPath: "/tmp/subagents/s1.jsonl",
        },
      ]}
    />,
  );
  const trigger = screen.getByRole("button", { name: /Explore.*Haiku 4\.5.*low.*running/i });
  expect(trigger).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("region", { name: "Explore details" })).toBeNull();

  await user.click(trigger);
  expect(trigger).toHaveAttribute("aria-expanded", "true");
  const details = screen.getByRole("region", { name: "Explore details" });
  expect([...details.querySelector(".kvs")!.children].map((cell) => cell.textContent)).toEqual([
    "Model",
    "Haiku 4.5 · low",
    "Used",
    "4 tool calls",
    "Tools",
    "Read, Grep",
    "Activity",
    "Scanning redirect handlers",
    "Transcript",
    "/tmp/subagents/s1.jsonl",
  ]);

  await user.click(trigger);
  expect(trigger).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("region", { name: "Explore details" })).toBeNull();
});
