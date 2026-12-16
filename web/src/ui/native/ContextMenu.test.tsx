import { fireEvent, render, screen } from "@testing-library/react";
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
