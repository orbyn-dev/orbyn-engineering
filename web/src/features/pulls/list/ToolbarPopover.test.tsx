import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { NativeSelect } from "../../../ui/native/NativeSelect";
import { ToolbarPopover } from "./ToolbarPopover";

afterEach(() => {
  document.documentElement.style.removeProperty("zoom");
  vi.restoreAllMocks();
});

/** An anchor button whose panel holds a disabled field and a link: nothing enabled takes focus on open. */
function Panel({ align, layout, width, sheetMaxHeightRatio }: { align?: "start" | "end"; layout?: "popover" | "sheet"; width?: number; sheetMaxHeightRatio?: number }) {
  const [open, setOpen] = useState<HTMLElement | null>(null);
  return (
    <>
      <button type="button" onClick={(event) => setOpen(event.currentTarget)}>Open</button>
      {open ? (
        <ToolbarPopover anchor={open} align={align} layout={layout} width={width} sheetMaxHeightRatio={sheetMaxHeightRatio} label="Linked threads" onClose={() => setOpen(null)}>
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

it("clamps end-aligned and start-aligned popovers in local CSS pixels under 125% root zoom", async () => {
  const user = userEvent.setup();
  document.documentElement.style.setProperty("zoom", "1.25");
  Object.defineProperty(window, "innerWidth", { value: 600, configurable: true });
  Object.defineProperty(window, "innerHeight", { value: 720, configurable: true });
  const offsetWidth = vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(470);

  const endView = render(<Panel align="end" width={470} />);
  const endTrigger = screen.getByRole("button", { name: "Open" });
  vi.spyOn(endTrigger, "getBoundingClientRect").mockReturnValue(new DOMRect(120, 120, 80, 30));
  await user.click(endTrigger);
  const endDialog = await screen.findByRole("dialog", { name: "Linked threads" });
  // Local viewport is 480x576; maxWidth clamps to 464px and right stays at 8px so left is +8px (not negative).
  expect(endDialog.style.maxWidth).toBe("464px");
  expect(endDialog.style.right).toBe("8px");
  expect(endDialog.style.left).toBe("");
  expect(endDialog.style.top).toBe("124px");
  expect(endDialog.style.maxHeight).toBe("444px");
  expect(endDialog.style.transformOrigin).toBe("top right");
  endView.unmount();

  offsetWidth.mockReturnValue(280);
  render(<Panel align="start" width={280} />);
  const startTrigger = screen.getByRole("button", { name: "Open" });
  vi.spyOn(startTrigger, "getBoundingClientRect").mockReturnValue(new DOMRect(450, 120, 80, 30));
  await user.click(startTrigger);
  const startDialog = await screen.findByRole("dialog", { name: "Linked threads" });
  expect(startDialog.style.left).toBe("192px");
  expect(startDialog.style.right).toBe("");
  expect(startDialog.style.transformOrigin).toBe("top left");
});

it("clamps phone sheet max-height to the scaled visual viewport height and respects custom ratios", async () => {
  const user = userEvent.setup();
  document.documentElement.style.setProperty("zoom", "1.25");
  Object.defineProperty(window, "innerWidth", { value: 390, configurable: true });
  Object.defineProperty(window, "innerHeight", { value: 844, configurable: true });
  const viewport = new EventTarget() as VisualViewport & { height: number };
  Object.defineProperty(viewport, "height", { value: 844, writable: true, configurable: true });
  const originalVisualViewport = window.visualViewport;
  Object.defineProperty(window, "visualViewport", { value: viewport, configurable: true });

  try {
    const view = render(<Panel layout="sheet" />);
    await user.click(screen.getByRole("button", { name: "Open" }));
    const sheet = await screen.findByRole("dialog", { name: "Linked threads" });
    expect(sheet).toHaveClass("pulls-sheet");
    expect(sheet.style.maxHeight).toBe("573px");

    // Shrinking visualViewport (e.g. virtual keyboard) clamps without window.innerHeight changing.
    viewport.height = 500;
    viewport.dispatchEvent(new Event("resize"));
    expect(sheet.style.maxHeight).toBe("340px");

    // Very short visualViewport (< 120 local px) never exceeds the visible height.
    viewport.height = 100;
    viewport.dispatchEvent(new Event("resize"));
    expect(sheet.style.maxHeight).toBe("80px");

    // Custom 0.8 ratio (ToolTrail) stays within 80% of scaled height.
    viewport.height = 844;
    view.rerender(<Panel layout="sheet" sheetMaxHeightRatio={0.8} />);
    expect(sheet.style.maxHeight).toBe("540px");
  } finally {
    Object.defineProperty(window, "visualViewport", { value: originalVisualViewport, configurable: true });
  }
});

it("clears desktop inline positioning when switching from popover to sheet", async () => {
  const user = userEvent.setup();
  Object.defineProperty(window, "innerWidth", { value: 900, configurable: true });
  Object.defineProperty(window, "innerHeight", { value: 720, configurable: true });
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(320);

  const view = render(<Panel align="start" layout="popover" width={320} />);
  const trigger = screen.getByRole("button", { name: "Open" });
  vi.spyOn(trigger, "getBoundingClientRect").mockReturnValue(new DOMRect(120, 80, 96, 26));
  await user.click(trigger);
  const dialog = await screen.findByRole("dialog", { name: "Linked threads" });
  expect(dialog.style.top).toBe("110px");
  expect(dialog.style.left).toBe("120px");
  expect(dialog.style.maxWidth).toBe("884px");

  view.rerender(<Panel align="start" layout="sheet" width={320} />);
  expect(dialog).toHaveClass("pulls-sheet");
  expect(dialog.style.top).toBe("");
  expect(dialog.style.bottom).toBe("");
  expect(dialog.style.left).toBe("");
  expect(dialog.style.right).toBe("");
  expect(dialog.style.maxWidth).toBe("");
  expect(dialog.style.transformOrigin).toBe("");
  expect(dialog.style.maxHeight).toBe("612px");
});

it("constrains desktop popover max-height at 720px and flips above when more room exists there (including under 125% zoom)", async () => {
  const user = userEvent.setup();
  Object.defineProperty(window, "innerWidth", { value: 900, configurable: true });
  Object.defineProperty(window, "innerHeight", { value: 720, configurable: true });
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(470);
  const offsetHeight = vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(660);

  const belowView = render(<Panel align="end" width={470} />);
  const topTrigger = screen.getByRole("button", { name: "Open" });
  vi.spyOn(topTrigger, "getBoundingClientRect").mockReturnValue(new DOMRect(400, 110, 90, 26));
  await user.click(topTrigger);
  const belowDialog = await screen.findByRole("dialog", { name: "Linked threads" });
  expect(belowDialog.style.top).toBe("140px");
  expect(belowDialog.style.bottom).toBe("");
  expect(belowDialog.style.maxHeight).toBe("572px");
  expect(belowDialog.style.transformOrigin).toBe("top right");
  belowView.unmount();

  // Zoomed 125% flip-above: local height is 576px, anchor top is 620 / 1.25 = 496px -> bottom = 84px, maxHeight = 484px.
  document.documentElement.style.setProperty("zoom", "1.25");
  offsetHeight.mockReturnValue(300);
  render(<Panel align="end" width={470} />);
  const bottomTrigger = screen.getByRole("button", { name: "Open" });
  vi.spyOn(bottomTrigger, "getBoundingClientRect").mockReturnValue(new DOMRect(400, 620, 90, 26));
  await user.click(bottomTrigger);
  const aboveDialog = await screen.findByRole("dialog", { name: "Linked threads" });
  expect(aboveDialog.style.top).toBe("");
  expect(aboveDialog.style.bottom).toBe("84px");
  expect(aboveDialog.style.maxHeight).toBe("484px");
  expect(aboveDialog.style.transformOrigin).toBe("bottom right");
});

it("UX-507: keeps a phone sheet open when selecting a portalled NativeSelect option, layers Escape, and still dismisses on outside scrim clicks", async () => {
  const user = userEvent.setup();
  vi.spyOn(window.history, "back").mockImplementation(() => undefined);
  function SheetWithSelect() {
    const [open, setOpen] = useState<HTMLElement | null>(null);
    const [step, setStep] = useState("");
    return <>
      <button type="button" onClick={(e) => setOpen(e.currentTarget)}>Open sheet</button>
      {open ? <ToolbarPopover anchor={open} layout="sheet" label="Watch setup" onClose={() => setOpen(null)}>{() =>
        <NativeSelect ariaLabel="Plan step" value={step} onChange={setStep} options={[{ value: "", label: "Checks only" }, { value: "verify", label: "Verify CSV" }]} />
      }</ToolbarPopover> : null}
    </>;
  }
  render(<SheetWithSelect />);
  await user.click(screen.getByRole("button", { name: "Open sheet" }));
  const sheet = await screen.findByRole("dialog", { name: "Watch setup" });
  const picker = screen.getByRole("button", { name: "Plan step" });

  await user.click(picker);
  const option = await screen.findByRole("option", { name: "Verify CSV" });
  expect(sheet.contains(option)).toBe(false);
  await user.click(option);
  expect(screen.getByRole("dialog", { name: "Watch setup" })).toBeVisible();
  expect(picker).toHaveTextContent("Verify CSV");
  expect(picker).toHaveFocus();

  await user.click(picker);
  expect(await screen.findByRole("listbox", { name: "Plan step" })).toBeVisible();
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("listbox")).toBeNull();
  expect(screen.getByRole("dialog", { name: "Watch setup" })).toBeVisible();
  expect(picker).toHaveFocus();

  fireEvent.mouseDown(document.querySelector<HTMLElement>(".pulls-scrim")!);
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Watch setup" })).toBeNull());
});

it("navigates role=menu items across groups with ArrowDown, ArrowUp, Home, and End while keeping search input Home/End intact", async () => {
  const user = userEvent.setup();
  function MenuWithSearchAndGroups() {
    const [open, setOpen] = useState<HTMLElement | null>(null);
    return (
      <>
        <button type="button" onClick={(e) => setOpen(e.currentTarget)}>Open menu</button>
        {open ? (
          <ToolbarPopover anchor={open} role="menu" label="Options" onClose={() => setOpen(null)}>
            {() => (
              <>
                <input aria-label="Search options" defaultValue="abc" />
                <div role="group" aria-label="Primary">
                  <button type="button" role="menuitemradio" aria-checked="true">First</button>
                  <button type="button" role="menuitemradio" aria-checked="false" disabled>Disabled</button>
                </div>
                <div role="group" aria-label="Secondary">
                  <button type="button" role="menuitemradio" aria-checked="false" aria-disabled="true">Aria disabled</button>
                  <button type="button" role="menuitemradio" aria-checked="false">Last</button>
                </div>
              </>
            )}
          </ToolbarPopover>
        ) : null}
      </>
    );
  }

  render(<MenuWithSearchAndGroups />);
  await user.click(screen.getByRole("button", { name: "Open menu" }));
  const search = screen.getByRole("textbox", { name: "Search options" });
  const first = screen.getByRole("menuitemradio", { name: "First" });
  const last = screen.getByRole("menuitemradio", { name: "Last" });
  expect(search).toHaveFocus();

  // Home/End inside input stay on input; ArrowUp from input jumps to last enabled menuitem; ArrowDown from input jumps to first.
  await user.keyboard("{Home}");
  expect(search).toHaveFocus();
  await user.keyboard("{End}");
  expect(search).toHaveFocus();
  await user.keyboard("{ArrowUp}");
  expect(last).toHaveFocus();
  await user.keyboard("{ArrowDown}");
  expect(first).toHaveFocus();
  await user.keyboard("{End}");
  expect(last).toHaveFocus();
  await user.keyboard("{Home}");
  expect(first).toHaveFocus();
  search.focus();
  await user.keyboard("{ArrowDown}");
  expect(first).toHaveFocus();
});
