import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { engines as fixtureEngines } from "../../../../mock/fixtures";
import type { EngineStatus } from "../../../generated/EngineStatus";
import { useWorkspace } from "../../../product/state/workspace";
import { setViewportWidth } from "../../../test-support";
import { CREW_ROLE_TOOLTIP } from "../../cursorthread";
import { auditA11y } from "../shared/a11yAudit.test-support";
import { CardMenu, cardItems } from "./CardMenu";
import { ReviewerPicker } from "./ReviewerPicker";

/** The reviewer picker behind Add reviewer lane: frames acp-status-crew-reviewer-picker and acp-status-crew-reviewer-picker-narrow. */
const row = (id: string, name: string, extra: Partial<EngineStatus> = {}): EngineStatus => ({
  ...fixtureEngines[0]!,
  id,
  name,
  installed: true,
  ...extra,
});
const REASON = "Orbyn cannot ask before it acts";

function mockProviders(entries: Array<{ id: string; labels: string[] }> = []) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      if (String(input).includes("/api/providers")) {
        return new Response(JSON.stringify({ providers: entries }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response("{}", { status: 404 });
    }),
  );
}

beforeEach(() => {
  mockProviders([
    { id: "kiro", labels: ["unmanaged", "not_verified"] },
    { id: "kimi", labels: ["not_verified"] },
  ]);
  useWorkspace.setState({
    engines: {
      data: [
        row("claude", "Claude Code"),
        row("kiro", "Kiro", {
          tier: "acp",
          auth: "unknown",
          capabilities: { ...fixtureEngines[0]!.capabilities, managed: false },
          crew_role: "reviewer_only",
          crew_role_reason: REASON,
        }),
        row("kimi", "Kimi Code", { tier: "acp", auth: "unknown", crew_role: "any" }),
        row("codex", "Codex", { auth: "logged_out", sign_in_command: "codex login" }),
        row("goose", "Goose", { tier: "acp", installed: false, auth: "unknown" }),
      ],
      error: null,
      loading: false,
    },
  });
});

const IDS = ["claude", "kiro", "kimi", "codex", "goose"];

function open(props: Partial<Parameters<typeof ReviewerPicker>[0]> = {}) {
  const onPick = vi.fn();
  const onClose = vi.fn();
  render(<ReviewerPicker name="Use next in the auth redirect" engines={IDS} onPick={onPick} onClose={onClose} {...props} />);
  return { onPick, onClose, dialog: screen.getByRole("dialog", { name: "Add reviewer lane" }) };
}

describe("the reviewer picker", () => {
  it("renders title, subtitle, helper note, search box, and registry status pills with Unmanaged, Not verified, and Reviewer only chips (frame acp-status-crew-reviewer-picker)", async () => {
    const { dialog } = open();
    expect(within(dialog).getByRole("heading", { name: "Add reviewer lane" })).toBeVisible();
    expect(dialog).toHaveTextContent("Use next in the auth redirect · Reviewer");
    expect(within(dialog).getByText("Reviewer only engines may review. They are never offered for a brief that writes.")).toBeVisible();
    expect(within(dialog).getByRole("searchbox", { name: "Search engines" })).toHaveFocus();

    const list = within(dialog).getByRole("list", { name: "Engines" });
    const items = within(list).getAllByRole("listitem");
    expect(items).toHaveLength(5);

    const kiroItem = items[1]!;
    await waitFor(() => expect(within(kiroItem).getByText("Not verified")).toBeVisible());
    expect(within(items[0]!).getByText("Ready")).toBeVisible();
    expect(within(kiroItem).getByText("Ready")).toBeVisible();
    expect(within(kiroItem).getByText("Unmanaged")).toBeVisible();
    const reviewerChip = within(kiroItem).getByText("Reviewer only");
    expect(reviewerChip).toBeVisible();
    expect(reviewerChip).toHaveAttribute("title", REASON);

    expect(within(items[2]!).getByText("Ready")).toBeVisible();
    expect(within(items[2]!).getByText("Not verified")).toBeVisible();
    expect(within(items[2]!).queryByText("Unmanaged")).toBeNull();
    expect(within(items[2]!).queryByText("Reviewer only")).toBeNull();

    expect(within(items[3]!).getByText("Needs sign-in")).toBeVisible();
    expect(within(items[4]!).getByText("Not found")).toBeVisible();
    expect(auditA11y(dialog)).toEqual([]);
  });

  it("falls back to CREW_ROLE_TOOLTIP on the Reviewer only chip when crew_role_reason is absent, and omits name prefix when name is empty", () => {
    useWorkspace.setState({
      engines: {
        data: [
          row("kiro", "Kiro", {
            tier: "acp",
            capabilities: { ...fixtureEngines[0]!.capabilities, managed: false },
            crew_role: "reviewer_only",
          }),
        ],
        error: null,
        loading: false,
      },
    });
    const { dialog } = open({ name: "", engines: ["kiro"] });
    expect(dialog.querySelector(".rp-sub")).toHaveTextContent(/^Reviewer$/);
    expect(within(dialog).getByText("Reviewer only")).toHaveAttribute("title", CREW_ROLE_TOOLTIP);
    expect(CREW_ROLE_TOOLTIP).toBe("Orbyn cannot ask before it acts");
  });

  it("allows selecting a startable reviewer_only and unmanaged engine and enables Add lane (frame acp-status-crew-reviewer-picker)", async () => {
    const user = userEvent.setup();
    const { dialog, onPick } = open();
    const addLane = within(dialog).getByRole("button", { name: "Add lane" });
    expect(addLane).toBeDisabled();

    const kiroRadio = within(dialog).getByRole("radio", { name: /^Kiro/ });
    expect(kiroRadio).toBeEnabled();
    await user.click(kiroRadio);
    expect(kiroRadio).toBeChecked();
    expect(addLane).toBeEnabled();

    await user.click(addLane);
    expect(onPick).toHaveBeenCalledTimes(1);
    expect(onPick).toHaveBeenCalledWith("kiro");
  });

  it("disables non-startable rows (Needs sign-in, Not found, Start failed, missing status) with clear reasons and never submits them", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({
      engines: {
        data: [
          row("claude", "Claude Code"),
          row("codex", "Codex", { auth: "logged_out", sign_in_command: "codex login" }),
          row("goose", "Goose", { installed: false }),
          row("opencode", "OpenCode", {
            start_issue: { kind: "failed", message: "The ACP server exited before ready.", at: "2026-11-07T15:00:00Z" },
          }),
        ],
        error: null,
        loading: false,
      },
    });
    const { dialog, onPick } = open({ engines: ["claude", "codex", "goose", "opencode", "missing"] });

    const codexRadio = within(dialog).getByRole("radio", { name: /^Codex/ });
    const gooseRadio = within(dialog).getByRole("radio", { name: /^Goose/ });
    const opencodeRadio = within(dialog).getByRole("radio", { name: /^OpenCode/ });
    const missingRadio = within(dialog).getByRole("radio", { name: /^missing/ });

    for (const radio of [codexRadio, gooseRadio, opencodeRadio, missingRadio]) {
      expect(radio).toBeDisabled();
    }

    expect(codexRadio).toHaveAccessibleDescription("Not signed in. Run codex login, then try again.");
    expect(gooseRadio).toHaveAccessibleDescription("Not installed on this computer.");
    expect(opencodeRadio).toHaveAccessibleDescription("The ACP server exited before ready.");
    expect(missingRadio).toHaveAccessibleDescription("Not installed on this computer.");
    expect(within(dialog).getAllByText("Not found")).toHaveLength(2);
    expect(within(dialog).getByText("Start failed")).toBeVisible();

    await user.click(within(dialog).getByText("Codex"));
    await user.click(within(dialog).getByText("Goose"));
    await user.keyboard("{Enter}");
    expect(within(dialog).getByRole("button", { name: "Add lane" })).toBeDisabled();
    expect(onPick).not.toHaveBeenCalled();
  });

  it("filters engines case-insensitively by name or id, shows empty message, and handles Enter submit and Cancel / Escape close", async () => {
    const user = userEvent.setup();
    const { dialog, onPick, onClose } = open();
    const search = within(dialog).getByRole("searchbox", { name: "Search engines" });

    // Enter before choosing does nothing.
    await user.keyboard("{Enter}");
    expect(onPick).not.toHaveBeenCalled();

    await user.type(search, "KI");
    expect(within(dialog).getAllByRole("radio").map((radio) => (radio as HTMLInputElement).value)).toEqual(["kiro", "kimi"]);

    await user.click(within(dialog).getByRole("radio", { name: /^Kimi Code/ }));
    expect(within(dialog).getByRole("button", { name: "Add lane" })).toBeEnabled();

    // Filtering out the picked engine disables Add lane and blocks Enter submit.
    await user.clear(search);
    await user.type(search, "claude");
    expect(within(dialog).getByRole("button", { name: "Add lane" })).toBeDisabled();
    await user.keyboard("{Enter}");
    expect(onPick).not.toHaveBeenCalled();

    await user.clear(search);
    await user.type(search, "zzz");
    expect(within(dialog).queryAllByRole("radio")).toHaveLength(0);
    expect(within(dialog).getByText("No engine matches.")).toBeVisible();

    await user.clear(search);
    await user.type(search, "kimi");
    await user.keyboard("{Enter}");
    expect(onPick).toHaveBeenCalledTimes(1);
    expect(onPick).toHaveBeenCalledWith("kimi");

    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(onClose).toHaveBeenCalledTimes(1);
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("supports a narrow 360px layout and declares responsive stacking rules in board.css (frame acp-status-crew-reviewer-picker-narrow)", () => {
    setViewportWidth(360);
    const { dialog } = open({ narrow: true });
    expect(dialog).toHaveClass("rp-dialog", "rv-dialog", "rv-narrow");
    expect(auditA11y(dialog)).toEqual([]);

    const css = readFileSync(join(process.cwd(), "src/features/crew/board/board.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    expect(css).toMatch(/\.rv-dialog\s*\{[^}]*width:\s*min\(480px,\s*calc\(100vw - 32px\)\);/);
    expect(css).toMatch(/\.rv-dialog\.rv-narrow\s*\{[^}]*width:\s*min\(328px,\s*calc\(100vw - 32px\)\);/);
    expect(css).toMatch(/@media\s*\(max-width:\s*640px\)\s*\{[\s\S]*?\.rv-dialog\s+\.rv-main\s*\{[^}]*flex-direction:\s*column;/);
    // Existing ReassignPicker rules stay intact.
    expect(css).toMatch(/\.rp-dialog\s*\{[^}]*width:\s*min\(440px,\s*calc\(100vw - 32px\)\);/);
  });
});

describe("CardMenu Add reviewer lane gating", () => {
  const card = {
    id: "t-1",
    name: "Use next in the auth redirect",
    kind: "implement",
    state: "running",
    engine: "claude",
    model: null,
    effort: null,
    owner: "Lead",
    updated_at: "2026-11-07T15:00:00Z",
    can_cancel: false,
    can_rerun: false,
    can_reassign: true,
    could_not_start: false,
    checks: null,
    working: null,
    needs_you: null,
    reason: null,
    stop_reason: null,
    stop_detail: null,
  };
  const actions = { can: () => ({ enabled: false, why: null }), ask: vi.fn(), reassign: vi.fn() };

  it("keeps Add reviewer lane Planned and disabled when onAddReviewer is omitted", () => {
    const items = cardItems(card, actions, ["claude"]);
    const item = items.find((one) => one.label === "Add reviewer lane");
    expect(item).toMatchObject({ label: "Add reviewer lane", disabled: true });
    expect(item?.onSelect).toBeUndefined();
  });

  it("wires onAddReviewer cleanly when passed to CardMenu", async () => {
    const user = userEvent.setup();
    const onAddReviewer = vi.fn();
    render(<CardMenu card={card} actions={actions} engines={["claude"]} onAddReviewer={onAddReviewer} />);
    await user.click(screen.getByRole("button", { name: /^Actions for Use next/ }));
    const item = await screen.findByRole("menuitem", { name: "Add reviewer lane" });
    expect(item).toBeEnabled();
    await user.click(item);
    expect(onAddReviewer).toHaveBeenCalledTimes(1);
  });
});
