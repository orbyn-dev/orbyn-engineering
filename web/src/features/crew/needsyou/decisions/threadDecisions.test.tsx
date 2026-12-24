import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import type { Thread } from "../../../../generated/Thread";
import type { Approval } from "../../../../generated/Approval";
import { useWorkspace } from "../../../../product/state/workspace";
import { NeedsRow } from "../NeedsYou";
import { threadDecisions } from "./threadDecisions";
import { PausedThreads } from "./PausedThreads";

const chat = { id: "t", project_id: "a", title: "Task", active_run: { id: "r", state: "awaiting_approval" } } as Thread;
it("opens the original chat with unified Open thread CTA and ignores past approvals", () => {
  const pending = { id: "a", thread_id: "t", run_id: "r", state: "pending", summary: "Write a file" } as Approval;
  const rows = threadDecisions({ t: chat }, [pending, { ...pending, id: "b", state: "expired" }]);
  expect(rows).toMatchObject([
    { id: "chat-approval:a", thread: "t", project: "a", actions: [{ key: "open-thread", label: "Open thread", primary: true }] },
  ]);
  expect(threadDecisions({ t: chat }, [])).toMatchObject([
    { id: "chat-input:r", kind: "questions", actions: [{ key: "open-thread", label: "Open thread", primary: true }] },
  ]);

  const { container } = render(<NeedsRow item={rows[0]!} handlers={{ act: () => undefined }} />);
  expect(container.querySelector(".bf-root")).toHaveAttribute("data-shape");
  const css = readFileSync(join(process.cwd(), "src/features/crew/needsyou/needsyou.css"), "utf8");
  expect(css).toMatch(/\.ny-fil\[aria-pressed="true"\]\s*\{[^}]*background:\s*var\(--color-primary\);[^}]*color:\s*var\(--color-onAccent\);/s);
  expect(css).toMatch(/\.ny-fil\s*\{[^}]*border:\s*1px solid var\(--color-borderStrong\);/s);
});

it.each(["crew", "subagent", "side"])("opens %s input requests on the parent chat", (relation) => {
  const worker = { ...chat, lifecycle: { relation, parent_thread_id: "parent" } } as Thread;
  expect(threadDecisions({ t: worker }, [])).toMatchObject([{ thread: "parent" }]);
});

it("separates a reset from a future pause and never counts either as a decision", () => {
  const paused = (id: string, at: number) => ({ ...chat, id, title: id, active_run: null,
    lifecycle: { limit: { resets_at: new Date(at).toISOString() } } }) as unknown as Thread;
  const threads = { later: paused("later", Date.now() + 60_000), past: paused("past", Date.now() - 5000) };
  expect(threadDecisions(threads, [])).toEqual([]);
  useWorkspace.setState({ threads });
  const view = render(<PausedThreads project="b" />);
  expect(screen.queryByText("Paused")).toBeNull();
  view.rerender(<PausedThreads project={null} />);
  expect(screen.getByText("Ready to retry")).toBeVisible();
  expect(screen.getByText(/Rate limited until/)).toBeVisible();
  expect(screen.getAllByText("Resume")).toHaveLength(1);
});
