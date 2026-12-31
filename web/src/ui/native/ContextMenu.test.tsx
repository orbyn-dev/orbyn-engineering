import { fireEvent, render, screen, within } from "@testing-library/react";
import { useRef, useState } from "react";
import { expect, it, vi } from "vitest";
import { ContextMenu } from "./ContextMenu";

it("keeps an anchored menu inside its open dialog for pointer and keyboard selection", () => {
  const choose = vi.fn();
  function Picker() {
    const anchor = useRef<HTMLButtonElement>(null);
    const [open, setOpen] = useState(false);
    return <dialog open aria-label="Switch branch">
      <button ref={anchor} onClick={() => setOpen(true)}>Choose repository</button>
      <ContextMenu open={open} anchorRef={anchor} ariaLabel="Repository" onClose={() => setOpen(false)}
        sections={[{ items: [{ id: "secondary", label: "Second repo", onSelect: choose }] }]} />
    </dialog>;
  }

  render(<Picker />);
  const trigger = screen.getByRole("button", { name: "Choose repository" });
  fireEvent.click(trigger);
  const item = screen.getByRole("menuitem", { name: "Second repo" });
  expect(screen.getByRole("dialog")).toContainElement(item);
  expect(item).toHaveFocus();
  fireEvent.click(item);
  expect(choose).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("menu")).toBeNull();
  expect(trigger).toHaveFocus();
});

it("exposes menuitemradio semantics, aria-checked, and arrow/home/end navigation across checked items", () => {
  render(
    <ContextMenu
      open
      ariaLabel="Repository"
      position={{ x: 10, y: 10 }}
      onClose={vi.fn()}
      sections={[
        {
          id: "repos",
          items: [
            { id: "app", label: "app", checked: true, onSelect: vi.fn() },
            { id: "disabled", label: "Disabled", checked: false, disabled: true, onSelect: vi.fn() },
            { id: "tools", label: "Tools", checked: false, onSelect: vi.fn() },
          ],
        },
        {
          id: "other",
          items: [{ id: "plain", label: "Manage", onSelect: vi.fn() }],
        },
      ]}
    />,
  );

  const menu = screen.getByRole("menu", { name: "Repository" });
  const app = within(menu).getByRole("menuitemradio", { name: "app" });
  const disabled = within(menu).getByRole("menuitemradio", { name: "Disabled" });
  const tools = within(menu).getByRole("menuitemradio", { name: "Tools" });
  const plain = within(menu).getByRole("menuitem", { name: "Manage" });

  expect(app).toHaveAttribute("aria-checked", "true");
  expect(disabled).toHaveAttribute("aria-checked", "false");
  expect(tools).toHaveAttribute("aria-checked", "false");
  expect(plain).not.toHaveAttribute("aria-checked");
  expect(app).toHaveFocus();

  fireEvent.keyDown(menu, { key: "ArrowDown" });
  expect(tools).toHaveFocus();

  fireEvent.keyDown(menu, { key: "End" });
  expect(plain).toHaveFocus();

  fireEvent.keyDown(menu, { key: "ArrowUp" });
  expect(tools).toHaveFocus();

  fireEvent.keyDown(menu, { key: "Home" });
  expect(app).toHaveFocus();
});

it("exposes accessible description only for description items while keeping shortcuts decorative and IDs unique", () => {
  render(
    <>
      <ContextMenu
        open
        ariaLabel="First menu"
        position={{ x: 10, y: 10 }}
        onClose={vi.fn()}
        sections={[{
          items: [
            { id: "tools", label: "Tools", checked: false, description: "Not trusted", onSelect: vi.fn() },
            { id: "rename", label: "Rename", shortcut: "⌘R", onSelect: vi.fn() },
          ],
        }]}
      />
      <ContextMenu
        open
        ariaLabel="Second menu"
        position={{ x: 200, y: 10 }}
        onClose={vi.fn()}
        sections={[{
          items: [
            { id: "tools", label: "Tools", checked: true, description: "Trusted", onSelect: vi.fn() },
            { id: "both", label: "Pull request #1", description: "Merged", shortcut: "M", onSelect: vi.fn() },
          ],
        }]}
      />
    </>,
  );

  const firstMenu = screen.getByRole("menu", { name: "First menu" });
  const secondMenu = screen.getByRole("menu", { name: "Second menu" });

  const firstTools = within(firstMenu).getByRole("menuitemradio", { name: "Tools" });
  const rename = within(firstMenu).getByRole("menuitem", { name: "Rename" });
  const secondTools = within(secondMenu).getByRole("menuitemradio", { name: "Tools" });
  const both = within(secondMenu).getByRole("menuitem", { name: "Pull request #1" });

  expect(firstTools).toHaveAccessibleDescription("Not trusted");
  expect(secondTools).toHaveAccessibleDescription("Trusted");
  expect(firstTools.getAttribute("aria-describedby")).not.toBe(secondTools.getAttribute("aria-describedby"));

  expect(rename).not.toHaveAttribute("aria-describedby");
  expect(rename).toHaveAccessibleDescription("");

  expect(both).toHaveAccessibleDescription("Merged");
});
