import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { ToolbarPopover } from "./ToolbarPopover";

afterEach(() => { vi.restoreAllMocks(); });

/** An anchor button whose panel holds a disabled field and a link: nothing enabled takes focus on open. */
function Panel({ align, width }: { align?: "start" | "end"; width?: number }) {
  const [open, setOpen] = useState<HTMLElement | null>(null);
  return (
    <>
      <button type="button" onClick={(event) => setOpen(event.currentTarget)}>Open</button>
      {open ? (
        <ToolbarPopover anchor={open} align={align} width={width} label="Linked threads" onClose={() => setOpen(null)}>
          {() => (
            <div>
              <input aria-label="Filter" disabled />
              <a href="#/threads/thread-1">Thread</a>
            </div>
          )}
        </ToolbarPopover>
      ) : null}
    </>
  );
}

it("takes focus itself when its only input is disabled", async () => {
  const user = userEvent.setup();
  render(<Panel />);
  await user.click(screen.getByRole("button", { name: "Open" }));
  // The disabled field cannot take focus, so the panel itself does: its label is announced and Tab reaches the link.
  expect(await screen.findByRole("dialog", { name: "Linked threads" })).toHaveFocus();
});

it("aligns start popovers to the trigger's left edge and clamps against the viewport right edge", async () => {
  const user = userEvent.setup();
  Object.defineProperty(window, "innerWidth", { value: 1280, configurable: true });
  const offsetWidth = vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(320);

  const first = render(<Panel align="start" width={320} />);
  const trigger = screen.getByRole("button", { name: "Open" });
  vi.spyOn(trigger, "getBoundingClientRect").mockReturnValue(new DOMRect(272, 80, 96, 26));
  await user.click(trigger);
  const dialog = await screen.findByRole("dialog", { name: "Linked threads" });
  expect(dialog.style.left).toBe("272px");
  expect(dialog.style.right).toBe("");
  expect(dialog.style.transformOrigin).toBe("top left");
  first.unmount();

  // Near the right edge: clamp left so the popover stays 8px inside window.innerWidth.
  render(<Panel align="start" width={320} />);
  const edgeTrigger = screen.getByRole("button", { name: "Open" });
  vi.spyOn(edgeTrigger, "getBoundingClientRect").mockReturnValue(new DOMRect(1100, 80, 96, 26));
  await user.click(edgeTrigger);
  const clamped = await screen.findByRole("dialog", { name: "Linked threads" });
  expect(clamped.style.left).toBe("952px");
  expect(clamped.style.transformOrigin).toBe("top left");
  offsetWidth.mockRestore();
});
