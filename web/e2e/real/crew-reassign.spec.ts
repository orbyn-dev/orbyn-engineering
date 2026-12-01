import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * Reassign engine (#2174 service, #2176 board) against the real service. Crew workers run only on macOS, so on this box no
 * engine can be routed a worker. The one task a lead can still make is one that pins an engine the machine does not have: the
 * service stores it, routes nowhere and leaves it `needs_person` with no run report, which the board draws as a card that could
 * not start.
 *
 * Covered: that card in the real Needs you column, its real menu, and the service's refusals of a reassign (an engine the
 * machine does not have, Codex), which change nothing.
 *
 * Not reachable here, honestly:
 * - The drop of the card on an engine chip, and its menu's "Start on <engine>" items. The board's engine chips list only the
 *   engines that cards of the crew are routed to; the only card on this box has none, so the menu shows its own disabled
 *   "No other engine is listed" and no engine can be chosen in the page.
 * - A task routed to an engine that then could not start, and the success of the route with a worker behind it. The route's
 *   success path is proved over HTTP in crates/orbynd/tests/crew_reassign.rs.
 */

const WINDOW = { width: 1280, height: 792 };
const PAGE_READY = 30_000;

let service: Service;

test.beforeAll(async () => {
  ({ service } = await startProject({ crewPreview: true, fakeEngines: true }));
});

test.afterAll(async () => {
  await service?.stop();
});

/** Has the lead call `crew_start` with a brief that pins an engine this machine does not have, and returns the task's id. */
async function unstartableTask(): Promise<string> {
  const projects = await service.api<{ id: string }[]>("GET", "/api/projects");
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projects[0]!.id, engine: "codex", title: "Crew lead" });
  const call = {
    brief: {
      kind: "implement",
      outcome: "Write note.txt and commit it.",
      inputs: [],
      files: [{ path: "note.txt", mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The note is committed."],
      budget: { turns: 5, minutes: 10 },
      engine: { id: "ghost", assigned_by: "lead" },
    },
    answer_key: { checks: [{ id: "chk-ok", kind: "command", params: { run: "exit 0" }, proves: "The command exits 0." }], protected_paths: [] },
  };
  await service.api("POST", `/api/threads/${thread.id}/runs`, { prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]` });
  await expect
    .poll(async () => (await service.api<{ active_run: unknown; last_run_state: string | null }>("GET", `/api/threads/${thread.id}`)).last_run_state, { timeout: 30_000 })
    .toBe("completed");
  const crews = await service.api<{ crews: { id: string }[] }>("GET", "/api/crew/flow/crews");
  expect(crews.crews).toHaveLength(1);
  const board = await service.api<{ columns: { cards: { id: string; could_not_start: boolean }[] }[] }>("GET", `/api/crew/flow/board?crew=${encodeURIComponent(crews.crews[0]!.id)}`);
  const cards = board.columns.flatMap((column) => column.cards);
  expect(cards).toHaveLength(1);
  expect(cards[0]!.could_not_start).toBe(true);
  return cards[0]!.id;
}

test("a task that could not start is a Needs you card whose reassign is refused or has no engine to pick", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const task = await unstartableTask();

  await page.goto(`${service.page}#/crew/board`);
  const needs = page.getByRole("region", { name: /^Needs you/ });
  const card = needs.locator(`[data-task="${task}"]`);
  await expect(card).toBeVisible({ timeout: PAGE_READY });
  await expect(card.getByText("Could not start")).toBeVisible();
  await expect(card.getByText("Not routed yet")).toBeVisible();

  // The page names no engine to drop the card on, so its menu says so and offers none.
  await card.getByRole("button", { name: /^Actions for / }).click();
  const item = page.getByRole("menuitem", { name: /Reassign engine/ });
  await expect(item).toBeDisabled();
  await expect(item).toContainText("No other engine is listed");
  await expect(page.getByRole("menuitem", { name: /^Start on / })).toHaveCount(0);
  await page.keyboard.press("Escape");

  // What a drop would send is refused by the real service for an engine it cannot use, and the task is as it was.
  for (const engine of ["no-such-engine", "codex"]) {
    await expect(service.api("POST", `/api/crew/tasks/${task}/reassign`, { engine })).rejects.toThrow(/409|task_busy|not set up to run crew workers/);
  }
  await page.reload();
  await expect(page.getByRole("region", { name: /^Needs you/ }).locator(`[data-task="${task}"]`)).toBeVisible({ timeout: PAGE_READY });
  const run = await service.api<{ state: string }>("GET", `/api/crew/flow/tasks/${task}/run`);
  expect(run.state).toBe("needs_person");
});
