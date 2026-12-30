import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { HistoryPop } from "./HistoryPop";
import type { HistoryEntry } from "./history";

const entry = (command: string, at = 1): HistoryEntry => ({ command, ok: null, at });

describe("HistoryPop rows and their result", () => {
  it("marks a command the shell said succeeded or failed, and says nothing for one it never reported", () => {
    const now = Date.now();
    const rows: HistoryEntry[] = [
      { command: "npm test", ok: false, at: now - 4 * 60_000 },
      { command: "npm run build", ok: true, at: now - 2 * 3_600_000 },
      { command: "ls", ok: null, at: now - 3 * 86_400_000 },
    ];
    render(<HistoryPop shell={rows} project={[]} scope="shell" onPick={() => undefined} onClose={() => undefined} />);
    // The check and the cross carry the result; a failed row also says so in words.
    expect(screen.getByLabelText("Failed")).toBeTruthy();
    expect(screen.getByLabelText("Succeeded")).toBeTruthy();
    expect(screen.getAllByLabelText(/Failed|Succeeded/)).toHaveLength(2);
    expect(screen.getByText("4 min ago · 1 failed")).toBeTruthy();
    expect(screen.getByText("2 hr ago")).toBeTruthy();
    expect(screen.getByText("3 d ago")).toBeTruthy();
  });
});

describe("HistoryPop with a multi-line command", () => {
  const command = "for f in a b; do\n  echo $f\ndone";
  it("shows one row with the lines joined by a separator, and picks the full text", async () => {
    const onPick = vi.fn();
    const user = userEvent.setup();
    render(<HistoryPop shell={[entry(command)]} project={[]} scope="shell" onPick={onPick} onClose={() => undefined} />);
    const row = await screen.findByText("for f in a b; do ⏎ echo $f ⏎ done");
    expect(screen.getAllByRole("option")).toHaveLength(1);
    expect(row.textContent).not.toContain("\n");
    await user.keyboard("{Enter}");
    expect(onPick).toHaveBeenCalledWith(command);
  });
  it("masks a secret on a later line in the row", async () => {
    render(<HistoryPop shell={[entry("echo hi\nexport TOKEN=abcdef")]} project={[]} scope="shell" onPick={() => undefined} onClose={() => undefined} />);
    expect(await screen.findByText("echo hi ⏎ export TOKEN=••••••")).toBeTruthy();
  });
});

describe("HistoryPop with a secret-named assignment", () => {
  it("masks a literal fallback in the value", async () => {
    render(<HistoryPop shell={[entry("export API_TOKEN=${TOKEN:-hunter2}")]} project={[]} scope="shell" onPick={() => undefined} onClose={() => undefined} />);
    expect(await screen.findByText("export API_TOKEN=••••••")).toBeTruthy();
  });
});

describe("HistoryPop as the input-history frames draw it", () => {
  const now = Date.now();
  // Oldest first, as the shell's history is kept: the newest row leads the list.
  const rows: HistoryEntry[] = [
    { command: "git status", ok: true, at: now - 3 * 86_400_000 },
    { command: "npm test --coverage", ok: true, at: now - 86_400_000 },
    { command: "npm test -- --watch", ok: true, at: now - 5 * 3_600_000 },
    { command: "npm test auth", ok: true, at: now - 2 * 3_600_000 },
    { command: "npm test", ok: false, at: now - 4 * 60_000 },
  ];

  it("input-history: names its scope, narrows as the person types with the match in bold, moves with the arrows, picks with Enter and closes with Escape", async () => {
    const onPick = vi.fn();
    const onClose = vi.fn();
    const user = userEvent.setup();
    render(<HistoryPop shell={rows} project={[{ command: "make lint", ok: null, at: now }]} scope="shell" onPick={onPick} onClose={onClose} />);
    expect(screen.getByRole("button", { name: "This shell, widen to this project" })).toHaveTextContent("This shell");
    expect(screen.getAllByRole("option")).toHaveLength(5);
    await user.type(screen.getByRole("textbox", { name: "Search history" }), "npm te");
    // Newest first, only the commands that match, and the matching part of each is bold.
    expect(screen.getAllByRole("option").map((option) => option.querySelector("code")?.textContent)).toEqual(["npm test", "npm test auth", "npm test -- --watch", "npm test --coverage"]);
    expect(screen.getAllByText("npm te", { selector: "b" })).toHaveLength(4);
    expect(screen.getAllByRole("option")[0]).toHaveAttribute("aria-selected", "true");
    await user.keyboard("{ArrowDown}");
    expect(screen.getAllByRole("option")[1]).toHaveAttribute("aria-selected", "true");
    await user.keyboard("{Enter}");
    expect(onPick).toHaveBeenCalledExactlyOnceWith("npm test auth");
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
    // The scope chip widens the search to the project's terminals.
    await user.click(screen.getByRole("button", { name: "This shell, widen to this project" }));
    expect(screen.getByRole("button", { name: "This project, narrow to this shell" })).toHaveTextContent("This project");
  });

  it("input-history-empty: says no command matches and keeps the search text, and says a shell with no history has none yet", async () => {
    const user = userEvent.setup();
    const { rerender } = render(<HistoryPop shell={rows} project={[]} scope="shell" onPick={() => undefined} onClose={() => undefined} />);
    const search = screen.getByRole("textbox", { name: "Search history" });
    await user.type(search, "kubectl rollo");
    expect(screen.getByText("No match.")).toBeVisible();
    expect(screen.queryAllByRole("option")).toHaveLength(0);
    expect(search).toHaveValue("kubectl rollo");
    rerender(<HistoryPop shell={[]} project={[]} scope="shell" onPick={() => undefined} onClose={() => undefined} />);
    expect(screen.getByText("Nothing run from this editor yet.")).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Search history" })).toHaveValue("kubectl rollo");
  });

  it("picks a history row on pointer click and closes on Escape from the scope button without bubbling", async () => {
    const onPick = vi.fn();
    const onClose = vi.fn();
    const onOuterKeyDown = vi.fn();
    const user = userEvent.setup();
    render(
      <div onKeyDown={onOuterKeyDown}>
        <HistoryPop
          shell={[entry("export API_TOKEN=secret123"), entry("git status")]}
          project={[]}
          scope="shell"
          onPick={onPick}
          onClose={onClose}
        />
      </div>,
    );

    const options = screen.getAllByRole("option");
    await user.click(options[1]!);
    expect(onPick).toHaveBeenCalledExactlyOnceWith("export API_TOKEN=secret123");

    const scopeButton = screen.getByRole("button", { name: "This shell, widen to this project" });
    scopeButton.focus();
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onOuterKeyDown).not.toHaveBeenCalled();
  });
});

describe("HistoryPop Shift+Tab reverse navigation and forward Tab pick (UX-622)", () => {
  const now = Date.now();
  const sample: HistoryEntry[] = [
    { command: "echo last", ok: true, at: now - 30_000 },
    { command: "echo middle", ok: true, at: now - 20_000 },
    { command: "echo first", ok: true, at: now - 10_000 },
  ];
  const positions = [
    { label: "first", downs: 0, query: "", expected: "echo first" },
    { label: "middle", downs: 1, query: "", expected: "echo middle" },
    { label: "last", downs: 2, query: "", expected: "echo last" },
    { label: "no match", downs: 0, query: "no_match_000", expected: null },
  ] as const;

  for (const scope of ["shell", "project"] as const) {
    const scopeName = scope === "shell" ? "This shell, widen to this project" : "This project, narrow to this shell";

    it.each(positions)(
      `moves focus to the scope button on Shift+Tab without picking ($label, ${scope} scope)`,
      async ({ downs, query }) => {
        const onPick = vi.fn();
        const onClose = vi.fn();
        const user = userEvent.setup();
        render(<HistoryPop shell={sample} project={sample} scope={scope} onPick={onPick} onClose={onClose} />);
        const search = screen.getByRole("textbox", { name: "Search history" });
        expect(search).toHaveFocus();
        if (query) await user.type(search, query);
        for (let i = 0; i < downs; i += 1) await user.keyboard("{ArrowDown}");

        await user.tab({ shift: true });

        expect(onPick).not.toHaveBeenCalled();
        expect(onClose).not.toHaveBeenCalled();
        expect(screen.getByRole("button", { name: scopeName })).toHaveFocus();

        await user.keyboard("{Escape}");
        expect(onClose).toHaveBeenCalledTimes(1);
        expect(onPick).not.toHaveBeenCalled();
      },
    );

    it.each(positions)(
      `picks on forward Tab only when a row is highlighted ($label, ${scope} scope)`,
      async ({ downs, query, expected }) => {
        const onPick = vi.fn();
        const onClose = vi.fn();
        const user = userEvent.setup();
        render(<HistoryPop shell={sample} project={sample} scope={scope} onPick={onPick} onClose={onClose} />);
        const search = screen.getByRole("textbox", { name: "Search history" });
        if (query) await user.type(search, query);
        for (let i = 0; i < downs; i += 1) await user.keyboard("{ArrowDown}");

        await user.tab();

        if (expected === null) expect(onPick).not.toHaveBeenCalled();
        else expect(onPick).toHaveBeenCalledExactlyOnceWith(expected);
        expect(onClose).not.toHaveBeenCalled();
      },
    );
  }
});
