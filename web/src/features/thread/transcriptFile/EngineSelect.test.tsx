import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import type { EngineStatus } from "../../../api/types";
import { makeTestEngine } from "../tests/threadFixtures";
import { EngineSelect } from "./EngineSelect";

const engines: EngineStatus[] = [
  makeTestEngine({ id: "claude", name: "Claude Code" }),
  makeTestEngine({ id: "codex", name: "Codex" }),
  makeTestEngine({ id: "kimi", name: "Kimi Code" }),
];

function assertClosedListbox(combo: HTMLElement) {
  expect(combo).toHaveAttribute("aria-expanded", "false");
  expect(combo.getAttribute("aria-controls")).toBeNull();
  expect(screen.queryByRole("listbox")).toBeNull();
}

function assertOpenListboxLink(combo: HTMLElement, expectedHost: HTMLElement) {
  expect(combo).toHaveAttribute("aria-expanded", "true");
  const controlsId = combo.getAttribute("aria-controls");
  expect(controlsId).toBeTruthy();
  if (!controlsId) throw new Error("expected aria-controls on open combobox");
  const listboxes = screen.getAllByRole("listbox");
  expect(listboxes).toHaveLength(1);
  const listbox = listboxes[0];
  if (!listbox) throw new Error("expected a mounted listbox");
  expect(listbox).toHaveAttribute("id", controlsId);
  expect(listbox.parentElement).toBe(expectedHost);
  expect(document.getElementById(controlsId)).toBe(listbox);
  return listbox;
}

describe("EngineSelect", () => {
  it("links aria-controls to the mounted document.body listbox on pointer and keyboard open and clears it on close", async () => {
    const user = userEvent.setup();
    function Harness() {
      const [value, setValue] = useState("claude");
      return (
        <div>
          <button type="button">Outside</button>
          <EngineSelect engines={engines} value={value} defaultEngine="claude" note={null} disabled={false} onChange={setValue} />
        </div>
      );
    }

    render(<Harness />);
    const combo = screen.getByRole("combobox", { name: "Engine: Claude Code" });
    assertClosedListbox(combo);

    await user.click(combo);
    assertOpenListboxLink(combo, document.body);

    await user.click(screen.getByRole("option", { name: /Codex/ }));
    const updatedCombo = screen.getByRole("combobox", { name: "Engine: Codex" });
    assertClosedListbox(updatedCombo);
    expect(updatedCombo).toHaveFocus();

    await user.keyboard("{ArrowDown}");
    assertOpenListboxLink(updatedCombo, document.body);
    await user.keyboard("{Escape}");
    assertClosedListbox(updatedCombo);
    expect(updatedCombo).toHaveFocus();

    await user.click(updatedCombo);
    assertOpenListboxLink(updatedCombo, document.body);
    await user.click(screen.getByRole("button", { name: "Outside" }));
    assertClosedListbox(updatedCombo);

    updatedCombo.focus();
    await user.keyboard("{ArrowUp}");
    assertOpenListboxLink(updatedCombo, document.body);
    await user.keyboard("{Escape}");
    assertClosedListbox(updatedCombo);
    expect(updatedCombo).toHaveFocus();
  });

  it("keeps distinct listbox IDs and valid aria-controls across multiple instances", async () => {
    const user = userEvent.setup();
    render(
      <div>
        <EngineSelect engines={engines} value="claude" defaultEngine="claude" note={null} disabled={false} onChange={vi.fn()} />
        <EngineSelect engines={engines} value="codex" defaultEngine="claude" note={null} disabled={false} onChange={vi.fn()} />
      </div>,
    );

    const comboA = screen.getByRole("combobox", { name: "Engine: Claude Code" });
    const comboB = screen.getByRole("combobox", { name: "Engine: Codex" });
    expect(comboA.getAttribute("aria-controls")).toBeNull();
    expect(comboB.getAttribute("aria-controls")).toBeNull();

    await user.click(comboA);
    const idA = comboA.getAttribute("aria-controls");
    expect(idA).toBeTruthy();
    expect(comboB.getAttribute("aria-controls")).toBeNull();
    if (!idA) throw new Error("expected aria-controls on first combobox");
    expect(document.getElementById(idA)).toBe(screen.getByRole("listbox"));

    comboB.focus();
    await user.keyboard("{ArrowDown}");
    const idB = comboB.getAttribute("aria-controls");
    expect(idB).toBeTruthy();
    if (!idB) throw new Error("expected aria-controls on second combobox");
    expect(idB).not.toBe(idA);
    expect(screen.getAllByRole("listbox")).toHaveLength(2);
    expect(document.getElementById(idA)).toHaveAttribute("role", "listbox");
    expect(document.getElementById(idB)).toHaveAttribute("role", "listbox");

    await user.keyboard("{Escape}");
    expect(comboB.getAttribute("aria-controls")).toBeNull();
    expect(comboB).toHaveFocus();
    expect(comboA.getAttribute("aria-controls")).toBe(idA);
    expect(screen.getAllByRole("listbox")).toHaveLength(1);
    expect(document.getElementById(idA)).toBe(screen.getByRole("listbox"));

    comboA.focus();
    await user.keyboard("{Escape}");
    expect(comboA.getAttribute("aria-controls")).toBeNull();
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("clears aria-controls immediately if disabled while open", async () => {
    const user = userEvent.setup();
    const { rerender } = render(
      <EngineSelect engines={engines} value="claude" defaultEngine="claude" note={null} disabled={false} onChange={vi.fn()} />,
    );

    const combo = screen.getByRole("combobox", { name: "Engine: Claude Code" });
    await user.click(combo);
    assertOpenListboxLink(combo, document.body);

    rerender(
      <EngineSelect engines={engines} value="claude" defaultEngine="claude" note={null} disabled={true} onChange={vi.fn()} />,
    );
    assertClosedListbox(combo);
  });
});
