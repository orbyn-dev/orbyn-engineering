import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * Reassign engine (#2174 service, #2176 board, #2223 menu) against the real service. Crew workers run only on macOS, so on this
 * box no engine can be routed a worker. The one task a lead can still make is one that pins an engine the machine does not have:
 * the service stores it, routes nowhere and leaves it `needs_person` with no run report, which the board draws as a card that
 * could not start.
 *
 * Covered: that card in the real Needs you column; its real menu's one "Reassign engine" item, which opens the writer picker listing every engine the service
 * reports as installed (not only the engines cards are routed to); the service's refusals of a reassign (an engine the machine
 * does not have, Codex), over HTTP and through the picker's Codex row, which show the service's words and change nothing; and
 * Claude picked in the picker, through its confirm: the person's cancel (Run page `cancelled`, `crew.task.cancel*` audit rows), the card
 * leaving Needs you after a reload, the board's own status line, and the note to the lead (as crates/orbynd/tests/crew_reassign.rs
 * asserts over HTTP).
 *
 * Not reachable here, honestly:
 * - The drop of the card on an engine chip: chips list only engines that cards of the crew are routed to, and the only card on
 *   this box has none. The menu is the way to the same route.
 * - The new worker the lead starts after the note, and a task routed to an engine that then could not start: workers are refused
 *   by the macOS restriction, and the fake lead does not act on the message.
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

test("a task that could not start offers every installed engine, refuses Codex and is reassigned on Claude", async ({ page }) => {
  test.setTimeout(150_000);
  await page.setViewportSize(WINDOW);
  const task = await unstartableTask();
  const engines = await service.api<{ id: string; installed: boolean }[]>("GET", "/api/engines");
  const installed = engines.filter((entry) => entry.installed).map((entry) => entry.id);
  expect(installed).toContain("claude");
  expect(installed).toContain("codex");

  await page.goto(`${service.page}#/crew/board`);
  const needs = page.getByRole("region", { name: /^Needs you/ });
  const card = needs.locator(`[data-task="${task}"]`);
  await expect(card).toBeVisible({ timeout: PAGE_READY });
  await expect(card.getByText("Could not start")).toBeVisible();
  await expect(card.getByText("Not routed yet")).toBeVisible();

  // The card has no route, so the picker lists every installed engine, one row each, and none is selected yet.
  const openMenu = async () => card.getByRole("button", { name: /^Actions for / }).click();
  const pick = async (id: string) => {
    await page.getByRole("menuitem", { name: "Reassign engine" }).click();
    await page.getByRole("dialog", { name: "Reassign engine" }).locator("label.rp-row", { has: page.locator(`input[value="${id}"]`) }).click();
    await page.getByRole("dialog", { name: "Reassign engine" }).getByRole("button", { name: "Reassign" }).click();
  };
  await openMenu();
  await expect(page.getByRole("menuitem", { name: /^Start on / })).toHaveCount(0);
  await page.getByRole("menuitem", { name: "Reassign engine" }).click();
  const picker = page.getByRole("dialog", { name: "Reassign engine" });
  await expect(picker.getByRole("radio")).toHaveCount(installed.length);
  await expect(picker.getByRole("button", { name: "Reassign" })).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(picker).toHaveCount(0);

  // What a drop would send is refused by the real service for an engine it cannot use, and the task is as it was.
  for (const engine of ["no-such-engine", "codex"]) {
    await expect(service.api("POST", `/api/crew/tasks/${task}/reassign`, { engine })).rejects.toThrow(/409|task_busy|not set up to run crew workers/);
  }

  // The menu lists Codex, and its confirm shows the service's refusal; nothing changes.
  await openMenu();
  await pick("codex");
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("Start this task on another engine?");
  await expect(dialog).toContainText("on codex");
  await dialog.getByRole("button", { name: "Reassign" }).click();
  await expect(card.getByRole("alert")).toContainText("not set up to run crew workers", { timeout: PAGE_READY });
  await card.getByRole("button", { name: "Dismiss" }).click();
  await page.reload();
  await expect(page.getByRole("region", { name: /^Needs you/ }).locator(`[data-task="${task}"]`)).toBeVisible({ timeout: PAGE_READY });
  expect((await service.api<{ state: string }>("GET", `/api/crew/flow/tasks/${task}/run`)).state).toBe("needs_person");
  expect(await cancelRows()).toBe(0);

  // Claude in the picker: cancel the task and ask the lead.
  await page.getByRole("region", { name: /^Needs you/ }).locator(`[data-task="${task}"]`).getByRole("button", { name: /^Actions for / }).click();
  await pick("claude");
  await page.getByRole("dialog").getByRole("button", { name: "Reassign" }).click();
  // The board reads again: the card leaves Needs you for the Stopped column (a rail, closed on a wide page), where it keeps the answer.
  await expect(page.getByRole("region", { name: /^Needs you/ }).locator(`[data-task="${task}"]`)).toHaveCount(0, { timeout: PAGE_READY });
  const stopped = page.getByRole("region", { name: /^Stopped · Cancelled, 1/ });
  await stopped.getByRole("button", { name: /Stopped · Cancelled/ }).click();
  await expect(stopped.locator(`[data-task="${task}"]`).getByRole("status")).toContainText("Cancelled. Its lead is asked to start it again.");

  await expect.poll(async () => (await service.api<{ state: string }>("GET", `/api/crew/flow/tasks/${task}/run`)).state).toBe("cancelled");
  expect(await cancelRows()).toBeGreaterThanOrEqual(2);
  await page.reload();
  await expect(page.getByRole("region", { name: /^Stopped · Cancelled, 1/ })).toBeVisible({ timeout: PAGE_READY });
  await expect(page.getByRole("region", { name: /^Needs you/ }).locator(`[data-task="${task}"]`)).toHaveCount(0);

  // The lead's thread took the note.
  const thread = (await service.api<{ id: string; title: string }[]>("GET", "/api/threads")).find((one) => one.title === "Crew lead")!;
  let finishes = 0;
  const frames = await service.events(thread.id, (frame) => {
    if (["RUN_FINISHED", "RUN_ERROR"].includes((frame as { event?: { type?: string } }).event?.type ?? "")) finishes += 1;
    return finishes >= 3;
  }, 60_000);
  const note = JSON.stringify(frames);
  expect(note).toContain("could not start");
  expect(note).toContain(task);
  expect(note).toContain("engine claude");

  // A second drop is refused: the task is cancelled now.
  await expect(service.api("POST", `/api/crew/tasks/${task}/reassign`, { engine: "claude" })).rejects.toThrow(/409|task_busy/);
});

/** The audit rows of the person's cancel. */
async function cancelRows(): Promise<number> {
  const rows = await service.api<{ action: string }[]>("GET", "/api/audit?limit=500");
  return rows.filter((row) => row.action.startsWith("crew.task.cancel")).length;
}
