import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { engines as fixtureEngines } from "../../../../mock/fixtures";
import { ApiFailure } from "../../../api/client";
import type { EngineStatus } from "../../../generated/EngineStatus";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { auditA11y } from "../shared/a11yAudit.test-support";
import { addReviewLane, LANE_INSTRUCTIONS_MAX, validateLaneInstructions, validLaneToken } from "../writes/api";
import { useWrites } from "../writes/store";
import { BoardView } from "./BoardView";

let mock: MockApi;

const row = (id: string, name: string, extra: Partial<EngineStatus> = {}): EngineStatus => ({
  ...fixtureEngines[0]!,
  id,
  name,
  installed: true,
  ...extra,
});

function setEngines() {
  useWorkspace.setState({
    engines: {
      data: [
        row("claude", "Claude Code"),
        row("kiro", "Kiro", {
          tier: "acp",
          auth: "unknown",
          capabilities: { ...fixtureEngines[0]!.capabilities, managed: false },
          crew_role: "reviewer_only",
          crew_role_reason: "Orbyn cannot ask before it acts",
        }),
        row("kimi", "Kimi Code", { tier: "acp", auth: "unknown", crew_role: "any" }),
        row("codex", "Codex", { auth: "logged_out", sign_in_command: "codex login" }),
        row("goose", "Goose", { tier: "acp", installed: false, auth: "unknown" }),
      ],
      error: null,
      loading: false,
    },
  });
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date("2026-11-07T15:00:00Z"));
  mock = installMockFetch();
  setEngines();
  useConnection.setState({ remote: false });
  useWrites.setState({ ops: {} });
  window.location.hash = "";
});

afterEach(() => {
  vi.useRealTimers();
});

const fetched = () => vi.mocked(fetch).mock.calls;
const posts = () => fetched().filter(([, init]) => init?.method === "POST");
const boardReads = () => fetched().filter(([url, init]) => String(url).includes("/api/crew/flow/board") && (init?.method ?? "GET") === "GET").length;
const column = (name: RegExp) => screen.getByRole("region", { name });

async function openBoard(scenario: "crew" | `crew-${string}` = "crew") {
  mock.reset(scenario);
  const user = userEvent.setup();
  render(<BoardView />);
  await screen.findByRole("region", { name: /^Queued/ });
  return user;
}

async function openCardMenu(user: ReturnType<typeof userEvent.setup>, region: RegExp, actionName: RegExp) {
  const col = column(region);
  await user.click(within(col).getByRole("button", { name: actionName }));
  return screen.findByRole("menu", { name: "Task actions" });
}

describe("review lane API validation helpers", () => {
  it("validates CrewToken lane names and Unicode codepoint instructions length", () => {
    expect(validLaneToken("correctness")).toBe(true);
    expect(validLaneToken("api-v2_check.1")).toBe(true);
    expect(validLaneToken("a".repeat(64))).toBe(true);
    for (const bad of ["", "Security!", "_lead", ".dot", "-dash", "a b", "a".repeat(65)]) {
      expect(validLaneToken(bad)).toBe(false);
    }

    expect(LANE_INSTRUCTIONS_MAX).toBe(1000);
    expect(validateLaneInstructions("")).toBeNull();
    expect(validateLaneInstructions("   ")).toBeNull();
    expect(validateLaneInstructions("x".repeat(1000))).toBeNull();
    // 1000 astral codepoints (UTF-16 length 2000, codepoint length 1000) is valid.
    expect(validateLaneInstructions("😀".repeat(1000))).toBeNull();
    expect(validateLaneInstructions("x".repeat(1001))).toBe("Keep instructions to 1000 characters or fewer.");
    expect(validateLaneInstructions("😀".repeat(1001))).toBe("Keep instructions to 1000 characters or fewer.");
  });

  it("validates id/lane client-side and omits blank instructions and undefined optional fields", async () => {
    mock.reset("crew");
    expect(() => addReviewLane("../bad", { lane: "correctness" })).toThrow(ApiFailure);
    expect(() => addReviewLane("b-running", { lane: "Security!" })).toThrow(ApiFailure);
    expect(() => addReviewLane("b-running", { lane: "correctness", instructions: "x".repeat(1001) })).toThrow(ApiFailure);
    expect(posts()).toHaveLength(0);

    const res = await addReviewLane("b-running", {
      lane: "correctness",
      engine: "kiro",
      when: "next_round",
      instructions: "   \n  ",
      tier: undefined,
    });
    expect(res).toMatchObject({ task: "b-running", lane: "correctness", when: "next_round", state: "queued", started: false });
    expect(posts()).toHaveLength(1);
    const [url, init] = posts()[0]!;
    expect(String(url)).toBe("/api/crew/flow/tasks/b-running/lanes");
    const body = JSON.parse(String(init?.body));
    expect(body).toEqual({ lane: "correctness", engine: "kiro", when: "next_round" });
    expect(Object.hasOwn(body, "instructions")).toBe(false);
    expect(Object.hasOwn(body, "tier")).toBe(false);
  });
});

describe("Add reviewer lane on Taskboard cards", () => {
  it("opens from a running card, defaults when to next_round, allows picking a reviewer_only/unmanaged engine, submits, shows status, and reloads", async () => {
    const user = await openBoard("crew");
    const readsBefore = boardReads();
    const menu = await openCardMenu(user, /^Running/, /^Actions for Use next/);
    await user.click(within(menu).getByRole("menuitem", { name: "Add reviewer lane" }));

    const dialog = await screen.findByRole("dialog", { name: "Add reviewer lane" });
    expect(within(dialog).getByText("Queues for the next review round.")).toBeVisible();
    expect(within(dialog).queryByLabelText("When")).toBeNull();
    expect(within(dialog).getByRole("combobox", { name: "Lane" })).toHaveValue("correctness");
    expect(within(dialog).getByRole("combobox", { name: "Tier" })).toHaveValue("");
    expect(auditA11y(dialog)).toEqual([]);

    // Non-startable engines (including uninstalled goose) are listed and disabled; reviewer_only/unmanaged kiro is enabled.
    expect(within(dialog).getByRole("radio", { name: /^Codex/ })).toBeDisabled();
    expect(within(dialog).getByRole("radio", { name: /^Goose/ })).toBeDisabled();
    const kiro = within(dialog).getByRole("radio", { name: /^Kiro/ });
    expect(kiro).toBeEnabled();
    await user.click(kiro);

    // Leave instructions whitespace-only to verify blank instructions are omitted from JSON body.
    await user.type(within(dialog).getByRole("textbox", { name: "Instructions (optional)" }), "   ");
    await user.click(within(dialog).getByRole("button", { name: "Add lane" }));

    await waitFor(() => expect(posts()).toHaveLength(1));
    const [url, init] = posts()[0]!;
    expect(String(url)).toBe("/api/crew/flow/tasks/b-running/lanes");
    expect(JSON.parse(String(init?.body))).toEqual({
      lane: "correctness",
      engine: "kiro",
      when: "next_round",
    });

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Add reviewer lane" })).toBeNull());
    const runningCard = column(/^Running/).querySelector<HTMLElement>('[data-task="b-running"]')!;
    expect(within(runningCard).getByRole("status")).toHaveTextContent("Queued correctness reviewer lane for the next round.");
    await waitFor(() => expect(boardReads()).toBeGreaterThan(readsBefore));
  });

  it("defaults when to now on a passed card with trimmed instructions and explicit lead tier, and supports switching to next_round", async () => {
    const user = await openBoard("crew");
    await user.click(within(column(/^Passed/)).getByRole("button", { name: /Passed/ }));
    const menu = await openCardMenu(user, /^Passed/, /^Actions for Fix the typo/);
    await user.click(within(menu).getByRole("menuitem", { name: "Add reviewer lane" }));

    const dialog = await screen.findByRole("dialog", { name: "Add reviewer lane" });
    const whenSelect = within(dialog).getByRole("combobox", { name: "When" });
    expect(whenSelect).toHaveValue("now");
    expect(auditA11y(dialog)).toEqual([]);

    await user.selectOptions(within(dialog).getByRole("combobox", { name: "Tier" }), "lead");
    await user.type(within(dialog).getByRole("textbox", { name: "Instructions (optional)" }), "  Check redirect edge cases  ");
    await user.click(within(dialog).getByRole("radio", { name: /^Kiro/ }));
    await user.click(within(dialog).getByRole("button", { name: "Add lane" }));

    await waitFor(() => expect(posts()).toHaveLength(1));
    expect(String(posts()[0]![0])).toBe("/api/crew/flow/tasks/b-pass1/lanes");
    expect(JSON.parse(String(posts()[0]![1]?.body))).toEqual({
      lane: "correctness",
      engine: "kiro",
      when: "now",
      tier: "lead",
      instructions: "Check redirect edge cases",
    });

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Add reviewer lane" })).toBeNull());
    const passedCard = column(/^Passed/).querySelector<HTMLElement>('[data-task="b-pass1"]')!;
    expect(within(passedCard).getByRole("status")).toHaveTextContent("Added correctness reviewer lane.");

    // Open again on passed card and switch to custom lane + next_round.
    const menu2 = await openCardMenu(user, /^Passed/, /^Actions for Fix the typo/);
    await user.click(within(menu2).getByRole("menuitem", { name: "Add reviewer lane" }));
    const dialog2 = await screen.findByRole("dialog", { name: "Add reviewer lane" });
    await user.selectOptions(within(dialog2).getByRole("combobox", { name: "Lane" }), "custom");
    await user.type(within(dialog2).getByRole("textbox", { name: "Custom lane name" }), "api-contracts");
    await user.selectOptions(within(dialog2).getByRole("combobox", { name: "When" }), "next_round");
    await user.click(within(dialog2).getByRole("radio", { name: /^Claude Code/ }));
    await user.click(within(dialog2).getByRole("button", { name: "Add lane" }));

    await waitFor(() => expect(posts()).toHaveLength(2));
    expect(JSON.parse(String(posts()[1]![1]?.body))).toEqual({
      lane: "api-contracts",
      engine: "claude",
      when: "next_round",
    });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Add reviewer lane" })).toBeNull());
    expect(within(passedCard).getByRole("status")).toHaveTextContent("Queued api-contracts reviewer lane for the next round.");
  });

  it("disables Add reviewer lane on stopped, cancelled, remote, and busy Waiting for the answer cards", async () => {
    const user = await openBoard("crew");

    // Stopped & cancelled cards in Stopped rail.
    await user.click(within(column(/^Stopped/)).getByRole("button", { name: /Stopped/ }));
    for (const action of [/^Actions for Add a rate limit/, /^Actions for Move the CHANGELOG/]) {
      const menu = await openCardMenu(user, /^Stopped/, action);
      const item = within(menu).getByRole("menuitem", { name: /Add reviewer lane/ });
      expect(item).toBeDisabled();
      expect(item).toHaveTextContent("Task has already ended");
      await user.keyboard("{Escape}");
    }

    // Remote computer gates active card.
    useConnection.setState({ remote: true });
    const remoteMenu = await openCardMenu(user, /^Running/, /^Actions for Use next/);
    const remoteItem = within(remoteMenu).getByRole("menuitem", { name: /Add reviewer lane/ });
    expect(remoteItem).toBeDisabled();
    expect(remoteItem).toHaveTextContent("Not available from another computer");
    await user.keyboard("{Escape}");

    // Busy write ("Waiting for the answer") gates active card.
    useConnection.setState({ remote: false });
    useWrites.setState({ ops: { "b-running": { kind: "cancel", phase: "busy" } } });
    const busyMenu = await openCardMenu(user, /^Running/, /^Actions for Use next/);
    const busyItem = within(busyMenu).getByRole("menuitem", { name: /Add reviewer lane/ });
    expect(busyItem).toBeDisabled();
    expect(busyItem).toHaveTextContent("Waiting for the answer");
    await user.keyboard("{Escape}");
    expect(posts()).toHaveLength(0);
  });

  it("disables Add reviewer lane on could_not_start cards", async () => {
    const user = await openBoard("crew-could-not-start");
    const refusedCard = document.querySelector<HTMLElement>('[data-task="b-refused1"]')!;
    await user.click(within(refusedCard).getByRole("button", { name: /^Actions for Rename returnTo/ }));
    const refusedMenu = await screen.findByRole("menu", { name: "Task actions" });
    const refusedItem = within(refusedMenu).getByRole("menuitem", { name: /Add reviewer lane/ });
    expect(refusedItem).toBeDisabled();
    expect(refusedItem).toHaveTextContent("Task has already ended");
    expect(posts()).toHaveLength(0);
  });

  it("validates custom lane token and instructions > 1000 chars client-side, and disables standard tier on security lane", async () => {
    const user = await openBoard("crew");
    const menu = await openCardMenu(user, /^Running/, /^Actions for Use next/);
    await user.click(within(menu).getByRole("menuitem", { name: "Add reviewer lane" }));
    const dialog = await screen.findByRole("dialog", { name: "Add reviewer lane" });

    // Pick standard tier first, then switch to security lane: standard must be disabled & cleared with inline note.
    const tierSelect = within(dialog).getByRole("combobox", { name: "Tier" });
    await user.selectOptions(tierSelect, "standard");
    expect(tierSelect).toHaveValue("standard");
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "Lane" }), "security");
    expect(within(dialog).getByText("Security and locked lanes require the lead tier.")).toBeVisible();
    expect(within(dialog).getByRole("option", { name: "Standard" })).toBeDisabled();
    expect(tierSelect).toHaveValue("");

    // Custom invalid token prevents submit and sends 0 POSTs.
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "Lane" }), "custom");
    await user.type(within(dialog).getByRole("textbox", { name: "Custom lane name" }), "Security!");
    await user.click(within(dialog).getByRole("radio", { name: /^Claude Code/ }));
    await user.click(within(dialog).getByRole("button", { name: "Add lane" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(/lowercase letters, digits/);
    expect(posts()).toHaveLength(0);

    // Fix custom lane, then exceed 1000 chars in instructions -> client-side alert and 0 POSTs.
    await user.clear(within(dialog).getByRole("textbox", { name: "Custom lane name" }));
    await user.type(within(dialog).getByRole("textbox", { name: "Custom lane name" }), "perf-pass");
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Instructions (optional)" }), {
      target: { value: "x".repeat(1001) },
    });
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Keep instructions to 1000 characters or fewer.");
    await user.click(within(dialog).getByRole("button", { name: "Add lane" }));
    expect(posts()).toHaveLength(0);
  });

  it("guards double-click with a single in-flight POST and keeps dialog open with preserved inputs on 409/500 refusal", async () => {
    const user = await openBoard("crew");
    const real = vi.mocked(fetch).getMockImplementation()!;
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let holdOnce = true;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (init?.method === "POST" && String(input).includes("/lanes") && holdOnce) {
        holdOnce = false;
        await gate;
        return new Response(JSON.stringify({ code: "lane_already_queued", message: "Lane security is already queued for the next round." }), {
          status: 409,
          headers: { "Content-Type": "application/json" },
        });
      }
      return real(input, init);
    });

    const menu = await openCardMenu(user, /^Running/, /^Actions for Use next/);
    await user.click(within(menu).getByRole("menuitem", { name: "Add reviewer lane" }));
    const dialog = await screen.findByRole("dialog", { name: "Add reviewer lane" });

    await user.selectOptions(within(dialog).getByRole("combobox", { name: "Lane" }), "security");
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "Tier" }), "lead");
    await user.type(within(dialog).getByRole("textbox", { name: "Instructions (optional)" }), "Check auth cookies");
    await user.click(within(dialog).getByRole("radio", { name: /^Kiro/ }));

    // Double-click while in flight: only 1 POST fires, buttons disable, Escape does not close while busy.
    await user.dblClick(within(dialog).getByRole("button", { name: "Add lane" }));
    expect(posts()).toHaveLength(1);
    expect(within(dialog).getByRole("button", { name: "Add lane" })).toBeDisabled();
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeDisabled();
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(screen.getByRole("dialog", { name: "Add reviewer lane" })).toBeVisible();

    // Release 409 refusal: dialog stays open with alert and all typed values preserved.
    release();
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Lane security is already queued for the next round.");
    expect(screen.getByRole("dialog", { name: "Add reviewer lane" })).toBeVisible();
    expect(within(dialog).getByRole("combobox", { name: "Lane" })).toHaveValue("security");
    expect(within(dialog).getByRole("combobox", { name: "Tier" })).toHaveValue("lead");
    expect(within(dialog).getByRole("textbox", { name: "Instructions (optional)" })).toHaveValue("Check auth cookies");
    expect(within(dialog).getByRole("radio", { name: /^Kiro/ })).toBeChecked();

    // Retry succeeds after refusal (also tests 500 mock failure first, then success).
    mock.fail("/api/crew/flow/tasks/b-running/lanes", 1, 500, "internal", "Service failed temporarily.", "POST");
    await user.click(within(dialog).getByRole("button", { name: "Add lane" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Service failed temporarily.");
    expect(within(dialog).getByRole("textbox", { name: "Instructions (optional)" })).toHaveValue("Check auth cookies");

    await user.click(within(dialog).getByRole("button", { name: "Add lane" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Add reviewer lane" })).toBeNull());
    expect(posts()).toHaveLength(3);
  });
});
