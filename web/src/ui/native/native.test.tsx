import { fireEvent, render, screen } from "@testing-library/react";
import { useRef, useState } from "react";
import { describe, expect, it, vi } from "vitest";
import {
  ContextMenu,
  DisclosureRow,
  NativeButton,
  NativeSelect,
  PaneSplitter,
  SearchPill,
  StatusPill,
  ThemePreviewCard,
  ToggleSwitch,
  UsageMeter,
  type ContextMenuSection,
  type NativeSelectOption,
  type StatusPillTone,
  type ThemePreviewMode,
} from "./index";

describe("DisclosureRow", () => {
  it("toggles uncontrolled visibility and wires aria-expanded / aria-controls", () => {
    const onOpenChange = vi.fn();
    render(
      <DisclosureRow
        title="Changed files"
        count={4}
        meta="2m ago"
        action={<button type="button">Stage all</button>}
        onOpenChange={onOpenChange}
      >
        <div>Diff content</div>
      </DisclosureRow>,
    );

    const trigger = screen.getByRole("button", { name: /Changed files/i });
    const panelId = trigger.getAttribute("aria-controls");
    expect(panelId).toBeTruthy();
    const panel = document.getElementById(panelId!);
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(panel).toHaveAttribute("data-open", "false");
    expect(panel).toHaveAttribute("aria-hidden", "true");
    expect(panel).toHaveAttribute("inert");
    expect(screen.getByText("4")).toBeInTheDocument();
    expect(screen.getByText("2m ago")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Stage all" }));
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(panel).toHaveAttribute("inert");
    expect(onOpenChange).not.toHaveBeenCalled();

    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(panel).toHaveAttribute("data-open", "true");
    expect(panel).toHaveAttribute("aria-hidden", "false");
    expect(panel).not.toHaveAttribute("inert");
    expect(onOpenChange).toHaveBeenCalledWith(true);

    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(panel).toHaveAttribute("data-open", "false");
    expect(panel).toHaveAttribute("aria-hidden", "true");
    expect(panel).toHaveAttribute("inert");
    expect(onOpenChange).toHaveBeenLastCalledWith(false);
  });

  it("supports controlled open state and defaultOpen", () => {
    const onOpenChange = vi.fn();
    const { rerender } = render(
      <DisclosureRow title="Controlled" open={false} onOpenChange={onOpenChange}>
        <span>Body</span>
      </DisclosureRow>,
    );

    const trigger = screen.getByRole("button", { name: "Controlled" });
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(trigger);
    expect(onOpenChange).toHaveBeenCalledWith(true);
    expect(trigger).toHaveAttribute("aria-expanded", "false");

    rerender(
      <DisclosureRow title="Controlled" open onOpenChange={onOpenChange}>
        <span>Body</span>
      </DisclosureRow>,
    );
    expect(trigger).toHaveAttribute("aria-expanded", "true");
  });

  it("renders expanded initially when defaultOpen is true", () => {
    render(
      <DisclosureRow title="Initially open" defaultOpen>
        <span>Expanded body</span>
      </DisclosureRow>,
    );

    const trigger = screen.getByRole("button", { name: "Initially open" });
    const panel = document.getElementById(trigger.getAttribute("aria-controls")!);
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(panel).toHaveAttribute("data-open", "true");
    expect(panel).toHaveAttribute("aria-hidden", "false");
    expect(panel).not.toHaveAttribute("inert");
    expect(screen.getByText("Expanded body")).toBeVisible();
  });

  it("moves focus from the body to the trigger when collapsed externally", () => {
    const { rerender } = render(
      <DisclosureRow title="Controlled row" open>
        <a href="#row-link">Inside link</a>
      </DisclosureRow>,
    );

    const trigger = screen.getByRole("button", { name: "Controlled row" });
    const panel = document.getElementById(trigger.getAttribute("aria-controls")!)!;
    const link = screen.getByRole("link", { name: "Inside link" });

    link.focus();
    expect(link).toHaveFocus();
    expect(panel).not.toHaveAttribute("inert");

    rerender(
      <DisclosureRow title="Controlled row" open={false}>
        <a href="#row-link">Inside link</a>
      </DisclosureRow>,
    );

    expect(panel).toHaveAttribute("inert");
    expect(trigger).toHaveFocus();
    expect(document.activeElement).not.toBe(document.body);
  });
});

describe("StatusPill", () => {
  it.each<[StatusPillTone, "dot" | "check" | "none"]>([
    ["working", "dot"],
    ["done", "check"],
    ["waiting", "dot"],
    ["failed", "dot"],
    ["preview", "none"],
    ["idle", "none"],
  ])("renders %s tone with %s indicator", (tone, indicator) => {
    const { container } = render(<StatusPill tone={tone} label={`Status ${tone}`} className="custom-pill" />);
    const pill = container.querySelector<HTMLElement>(".native-status-pill");
    expect(pill).toHaveAttribute("data-tone", tone);
    expect(pill).toHaveClass(`native-status-pill-${tone}`, "custom-pill");
    expect(screen.getByText(`Status ${tone}`)).toBeInTheDocument();
    expect(container.querySelector(".native-status-pill-dot") !== null).toBe(indicator === "dot");
    expect(container.querySelector("svg.native-status-pill-icon") !== null).toBe(indicator === "check");
  });
});

describe("UsageMeter", () => {
  it("clamps values to 0-100 and applies normal, warn (>=80), and danger (>=95) tones", () => {
    const { rerender, container } = render(
      <UsageMeter value={42} label="Context" valueLabel="42%" sublabel="42k / 100k tokens" />,
    );

    const bar = screen.getByRole("progressbar", { name: "Context" });
    expect(bar).toHaveAttribute("aria-valuenow", "42");
    expect(bar).toHaveAttribute("aria-valuemin", "0");
    expect(bar).toHaveAttribute("aria-valuemax", "100");
    expect(bar).toHaveAttribute("data-tone", "normal");
    expect(container.querySelector(".native-usage-meter-fill")).toHaveStyle({ width: "42%" });
    expect(screen.getByText("42k / 100k tokens")).toBeInTheDocument();

    rerender(<UsageMeter value={80} label="Context" />);
    expect(bar).toHaveAttribute("data-tone", "warn");
    expect(container.querySelector(".native-usage-meter-fill")).toHaveClass("native-usage-meter-fill-warn");

    rerender(<UsageMeter value={95} label="Context" />);
    expect(bar).toHaveAttribute("data-tone", "danger");
    expect(container.querySelector(".native-usage-meter-fill")).toHaveClass("native-usage-meter-fill-danger");

    rerender(<UsageMeter value={140} label="Context" />);
    expect(bar).toHaveAttribute("aria-valuenow", "100");
    expect(bar).toHaveAttribute("data-tone", "danger");
    expect(container.querySelector(".native-usage-meter-fill")).toHaveStyle({ width: "100%" });

    rerender(<UsageMeter value={-12} label="Context" />);
    expect(bar).toHaveAttribute("aria-valuenow", "0");
    expect(bar).toHaveAttribute("data-tone", "normal");
    expect(container.querySelector(".native-usage-meter-fill")).toHaveStyle({ width: "0%" });
  });
});

describe("PaneSplitter", () => {
  it("keeps keyboard and subsequent drags available after rejected capture", () => {
    const onDelta = vi.fn();
    const onResizeEnd = vi.fn();
    render(<PaneSplitter orientation="vertical" label="Resize sidebar" onDelta={onDelta} onResizeEnd={onResizeEnd} />);
    const sep = screen.getByRole("separator", { name: "Resize sidebar" });
    sep.setPointerCapture = vi.fn().mockImplementationOnce(() => {
      throw new DOMException("Pointer no longer active", "NotFoundError");
    });
    fireEvent.pointerDown(sep, { pointerId: 1, button: 0, clientX: 200 });
    expect(sep).not.toHaveAttribute("data-dragging");
    fireEvent.keyDown(sep, { key: "ArrowRight" });
    expect(onDelta).toHaveBeenCalledWith(16);
    fireEvent.pointerDown(sep, { pointerId: 2, button: 0, clientX: 210 });
    fireEvent.pointerMove(sep, { pointerId: 2, clientX: 250 });
    fireEvent.pointerUp(sep, { pointerId: 2 });
    expect(onDelta).toHaveBeenLastCalledWith(40);
    expect(onResizeEnd).toHaveBeenCalledTimes(2);
  });

  it("keeps the original pointer in control until the drag ends", () => {
    const onDelta = vi.fn();
    const onResizeEnd = vi.fn();
    render(<PaneSplitter orientation="vertical" label="Resize sidebar" onDelta={onDelta} onResizeEnd={onResizeEnd} />);
    const sep = screen.getByRole("separator", { name: "Resize sidebar" });
    const capture = vi.fn();
    sep.setPointerCapture = capture;

    fireEvent.pointerDown(sep, { pointerId: 1, button: 0, clientX: 200 });
    fireEvent.pointerDown(sep, { pointerId: 2, button: 0, clientX: 280 });
    fireEvent.pointerMove(sep, { pointerId: 2, clientX: 310 });
    fireEvent.pointerUp(sep, { pointerId: 2 });
    fireEvent.keyDown(sep, { key: "ArrowRight" });
    expect(capture).toHaveBeenCalledTimes(1);
    expect(onDelta).not.toHaveBeenCalled();
    expect(onResizeEnd).not.toHaveBeenCalled();

    fireEvent.pointerMove(sep, { pointerId: 1, clientX: 220 });
    fireEvent.pointerUp(sep, { pointerId: 1 });
    expect(onDelta).toHaveBeenCalledWith(20);
    expect(onResizeEnd).toHaveBeenCalledTimes(1);
  });

  it("resizes via pointer drag and keyboard arrows (including Shift large step)", () => {
    const onDelta = vi.fn();
    const onResizeEnd = vi.fn();
    render(
      <PaneSplitter
        orientation="vertical"
        label="Resize sidebar"
        onDelta={onDelta}
        onResizeEnd={onResizeEnd}
      />,
    );

    const sep = screen.getByRole("separator", { name: "Resize sidebar" });
    expect(sep).toHaveAttribute("aria-orientation", "vertical");
    expect(sep).toHaveAttribute("tabindex", "0");
    for (const a of ["aria-valuenow", "aria-valuemin", "aria-valuemax", "aria-valuetext"]) expect(sep).not.toHaveAttribute(a);

    const capture = vi.fn();
    const release = vi.fn();
    sep.setPointerCapture = capture;
    sep.hasPointerCapture = () => true;
    sep.releasePointerCapture = release;

    fireEvent.pointerDown(sep, { button: 0, pointerId: 1, clientX: 200 });
    expect(capture).toHaveBeenCalledWith(1);
    expect(sep).toHaveAttribute("data-dragging", "true");

    fireEvent.pointerMove(sep, { pointerId: 1, clientX: 224 });
    fireEvent.pointerMove(sep, { pointerId: 1, clientX: 214 });
    expect(onDelta).toHaveBeenNthCalledWith(1, 24);
    expect(onDelta).toHaveBeenNthCalledWith(2, -10);

    fireEvent.pointerUp(sep, { pointerId: 1, clientX: 214 });
    expect(release).toHaveBeenCalledWith(1);
    expect(sep).not.toHaveAttribute("data-dragging");
    expect(onResizeEnd).toHaveBeenCalledTimes(1);
    onDelta.mockClear(); onResizeEnd.mockClear();

    fireEvent.keyDown(sep, { key: "ArrowRight" });
    fireEvent.keyDown(sep, { key: "ArrowLeft", shiftKey: true });
    fireEvent.keyDown(sep, { key: "ArrowUp" });
    expect(onDelta).toHaveBeenNthCalledWith(1, 16);
    expect(onDelta).toHaveBeenNthCalledWith(2, -48);
    expect(onDelta).toHaveBeenCalledTimes(2);
    expect(onResizeEnd).toHaveBeenCalledTimes(2);
  });

  it("handles horizontal pointer drag and Up/Down keyboard arrows", () => {
    const onDelta = vi.fn();
    const onResizeEnd = vi.fn();
    render(
      <PaneSplitter
        orientation="horizontal"
        label="Resize terminal"
        step={10}
        largeStep={30}
        onDelta={onDelta}
        onResizeEnd={onResizeEnd}
      />,
    );

    const sep = screen.getByRole("separator", { name: "Resize terminal" });
    expect(sep).toHaveAttribute("aria-orientation", "horizontal");

    fireEvent.pointerDown(sep, { button: 0, pointerId: 2, clientY: 100 });
    fireEvent.pointerMove(sep, { pointerId: 2, clientY: 135 });
    fireEvent.pointerCancel(sep, { pointerId: 2, clientY: 135 });
    expect(onDelta).toHaveBeenCalledWith(35);
    expect(onResizeEnd).toHaveBeenCalledTimes(1);

    onDelta.mockClear();
    fireEvent.keyDown(sep, { key: "ArrowUp" });
    fireEvent.keyDown(sep, { key: "ArrowDown", shiftKey: true });
    fireEvent.keyDown(sep, { key: "ArrowLeft" });
    expect(onDelta).toHaveBeenNthCalledWith(1, -10);
    expect(onDelta).toHaveBeenNthCalledWith(2, 30);
    expect(onDelta).toHaveBeenCalledTimes(2);
  });

  it("clamps and updates ARIA values on drag and arrows in both orientations", () => {
    const Box = ({ o }: { o: "vertical" | "horizontal" }) => { const [v, setV] = useState(200); return <PaneSplitter orientation={o} label={`R-${o}`} value={v} min={100} max={300} valueText={`${v} px`} title="Drag" onDelta={(d) => setV((p) => Math.min(300, Math.max(100, p + d)))} />; };
    const { rerender } = render(<PaneSplitter orientation="vertical" label="C" value={450} min={100} max={300} valueText="300 px" title="Drag" onDelta={vi.fn()} />);
    const c = screen.getByRole("separator", { name: "C" });
    for (const [k, val] of [["aria-valuenow", "300"], ["aria-valuemin", "100"], ["aria-valuemax", "300"], ["aria-valuetext", "300 px"], ["title", "Drag"]] as const) expect(c).toHaveAttribute(k, val);
    rerender(<PaneSplitter orientation="vertical" label="C" value={20} min={100} max={300} onDelta={vi.fn()} />); expect(c).toHaveAttribute("aria-valuenow", "100");
    rerender(<PaneSplitter orientation="vertical" label="C" value={250} min={300} max={200} valueText="250 px" onDelta={vi.fn()} />); for (const [k, val] of [["aria-valuemin", "300"], ["aria-valuemax", "300"], ["aria-valuenow", "300"]] as const) expect(c).toHaveAttribute(k, val);
    rerender(<PaneSplitter orientation="vertical" label="C" value={Number.NaN} min={100} max={300} valueText="NaN px" onDelta={vi.fn()} />); expect(c).not.toHaveAttribute("aria-valuenow"); expect(c).not.toHaveAttribute("aria-valuetext");
    for (const [o, k1, k2, delta] of [["vertical", "ArrowRight", "ArrowLeft", { clientX: 150 }], ["horizontal", "ArrowDown", "ArrowUp", { clientY: 120 }]] as const) {
      rerender(<Box key={o} o={o} />);
      const s = screen.getByRole("separator", { name: `R-${o}` });
      fireEvent.keyDown(s, { key: k1 }); expect(s).toHaveAttribute("aria-valuenow", "216");
      fireEvent.keyDown(s, { key: k2, shiftKey: true }); expect(s).toHaveAttribute("aria-valuenow", "168"); expect(s).toHaveAttribute("aria-valuetext", "168 px");
      fireEvent.pointerDown(s, { button: 0, pointerId: 1, clientX: 200, clientY: 100 }); fireEvent.pointerMove(s, { pointerId: 1, ...delta });
      expect(s).toHaveAttribute("aria-valuenow", o === "vertical" ? "118" : "188");
    }
  });
});

describe("NativeButton", () => {
  it("renders variants, sizes, icon, and busy disabled state", () => {
    const onClick = vi.fn();
    const { rerender } = render(
      <NativeButton variant="primary" size="lg" icon={<span data-testid="btn-icon">+</span>} onClick={onClick}>
        Create
      </NativeButton>,
    );

    const btn = screen.getByRole("button", { name: "Create" });
    expect(btn).toHaveAttribute("data-variant", "primary");
    expect(btn).toHaveAttribute("data-size", "lg");
    expect(screen.getByTestId("btn-icon")).toBeInTheDocument();
    fireEvent.click(btn);
    expect(onClick).toHaveBeenCalledTimes(1);

    rerender(
      <NativeButton variant="danger" size="sm" busy onClick={onClick}>
        Delete
      </NativeButton>,
    );
    const busyBtn = screen.getByRole("button", { name: "Delete" });
    expect(busyBtn).toBeDisabled();
    expect(busyBtn).toHaveAttribute("aria-busy", "true");
    expect(busyBtn).toHaveAttribute("data-variant", "danger");
    fireEvent.click(busyBtn);
    expect(onClick).toHaveBeenCalledTimes(1);
  });
});

describe("ToggleSwitch", () => {
  it("toggles aria-checked via click and label, and respects disabled", () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <ToggleSwitch
        checked={false}
        onChange={onChange}
        label="Auto-approve reads"
        description="Allow read-only tools without prompting"
      />,
    );

    const sw = screen.getByRole("switch", { name: "Auto-approve reads" });
    expect(sw).toHaveAttribute("aria-checked", "false");
    expect(screen.getByText("Allow read-only tools without prompting")).toBeInTheDocument();

    fireEvent.click(sw);
    expect(onChange).toHaveBeenCalledWith(true);

    rerender(
      <ToggleSwitch checked onChange={onChange} label="Auto-approve reads" />,
    );
    expect(sw).toHaveAttribute("aria-checked", "true");
    fireEvent.click(screen.getByText("Auto-approve reads"));
    expect(onChange).toHaveBeenLastCalledWith(false);

    onChange.mockClear();
    rerender(
      <ToggleSwitch checked disabled onChange={onChange} label="Auto-approve reads" />,
    );
    expect(sw).toBeDisabled();
    fireEvent.click(sw);
    expect(onChange).not.toHaveBeenCalled();
  });
});

describe("NativeSelect", () => {
  const OPTIONS: NativeSelectOption[] = [
    { value: "fast", label: "Fast" },
    { value: "balanced", label: "Balanced" },
    { value: "thorough", label: "Thorough", disabled: true },
    { value: "max", label: "Max" },
  ];

  it("opens, navigates with arrow keys skipping disabled options, selects on Enter, and returns focus on Escape", () => {
    function SelectHarness() {
      const [val, setVal] = useState("fast");
      return <NativeSelect options={OPTIONS} value={val} onChange={setVal} ariaLabel="Reasoning effort" />;
    }

    render(<SelectHarness />);
    const trigger = screen.getByRole("button", { name: "Reasoning effort" });
    expect(trigger).toHaveTextContent("Fast");
    expect(trigger).toHaveAttribute("aria-expanded", "false");

    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    const listbox = screen.getByRole("listbox", { name: "Reasoning effort" });
    expect(screen.getByRole("option", { name: "Fast" })).toHaveAttribute("aria-selected", "true");

    // ArrowDown -> Balanced, ArrowDown -> skips disabled Thorough -> Max, Enter selects Max
    fireEvent.keyDown(listbox, { key: "ArrowDown" });
    fireEvent.keyDown(listbox, { key: "ArrowDown" });
    fireEvent.keyDown(listbox, { key: "Enter" });

    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(trigger).toHaveTextContent("Max");
    expect(document.activeElement).toBe(trigger);

    // Reopen and press Escape -> closes and returns focus to trigger
    fireEvent.click(trigger);
    expect(screen.getByRole("listbox")).toBeInTheDocument();
    fireEvent.keyDown(screen.getByRole("option", { name: "Max" }), { key: "Escape" });
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(document.activeElement).toBe(trigger);
  });

  it("portals its listbox into an ancestor open dialog so top-layer modals remain interactive", () => {
    function DialogSelectHarness() {
      const [val, setVal] = useState("fast");
      return (
        <dialog open data-testid="modal-host">
          <NativeSelect options={OPTIONS} value={val} onChange={setVal} ariaLabel="Dialog effort" />
        </dialog>
      );
    }

    render(<DialogSelectHarness />);
    const dialog = screen.getByTestId("modal-host");
    const trigger = screen.getByRole("button", { name: "Dialog effort" });

    fireEvent.click(trigger);

    const listbox = screen.getByRole("listbox", { name: "Dialog effort" });
    expect(dialog.contains(listbox)).toBe(true);
    expect(listbox.parentElement).toBe(dialog);
    expect(listbox.parentElement).not.toBe(document.body);

    fireEvent.click(screen.getByRole("option", { name: "Balanced" }));
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(trigger).toHaveTextContent("Balanced");
    expect(trigger).toHaveAttribute("aria-expanded", "false");
  });
});

describe("ContextMenu", () => {
  it("renders sections, dividers, shortcuts, destructive styling, and returns focus on Escape", () => {
    const onRename = vi.fn();
    const onDelete = vi.fn();

    function MenuHarness() {
      const anchorRef = useRef<HTMLButtonElement>(null);
      const [open, setOpen] = useState(false);
      const sections: ContextMenuSection[] = [
        {
          id: "edit",
          items: [
            { id: "rename", label: "Rename", shortcut: "R", onSelect: onRename },
            { id: "pin", label: "Pin", shortcut: "P", onSelect: vi.fn() },
          ],
        },
        {
          id: "danger",
          items: [
            { id: "archive", label: "Archive", shortcut: "A", destructive: true, onSelect: onDelete },
          ],
        },
      ];

      return (
        <>
          <button ref={anchorRef} type="button" onClick={() => setOpen(true)}>
            Thread actions
          </button>
          <ContextMenu
            sections={sections}
            open={open}
            onClose={() => setOpen(false)}
            anchorRef={anchorRef}
            ariaLabel="Thread actions menu"
          />
        </>
      );
    }

    render(<MenuHarness />);
    const anchor = screen.getByRole("button", { name: "Thread actions" });
    anchor.focus();
    fireEvent.click(anchor);

    const menu = screen.getByRole("menu", { name: "Thread actions menu" });
    expect(menu).toBeInTheDocument();
    expect(screen.getByRole("separator")).toBeInTheDocument();
    expect(screen.getByText("R")).toBeInTheDocument();
    expect(screen.getByText("P")).toBeInTheDocument();
    expect(screen.getByText("A")).toBeInTheDocument();

    const archiveItem = screen.getByRole("menuitem", { name: "Archive" });
    expect(archiveItem).toHaveAttribute("data-destructive", "true");

    // Escape closes and returns focus to anchor
    fireEvent.keyDown(archiveItem, { key: "Escape" });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(document.activeElement).toBe(anchor);

    // Reopen and click Rename
    fireEvent.click(anchor);
    fireEvent.click(screen.getByRole("menuitem", { name: "Rename" }));
    expect(onRename).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });
});

describe("SearchPill", () => {
  it("handles typing, toggles shortcut vs clear button, and invokes onClear", () => {
    const onClear = vi.fn();

    function SearchHarness() {
      const [query, setQuery] = useState("");
      return (
        <SearchPill
          value={query}
          onChange={setQuery}
          placeholder="Filter threads"
          shortcut="⌘K"
          onClear={onClear}
        />
      );
    }

    render(<SearchHarness />);
    const input = screen.getByRole("searchbox", { name: "Filter threads" });
    expect(screen.getByText("⌘K")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Clear search" })).not.toBeInTheDocument();

    fireEvent.change(input, { target: { value: "native" } });
    expect(input).toHaveValue("native");
    expect(screen.queryByText("⌘K")).not.toBeInTheDocument();

    const clearBtn = screen.getByRole("button", { name: "Clear search" });
    fireEvent.click(clearBtn);
    expect(input).toHaveValue("");
    expect(onClear).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(input);
    expect(screen.getByText("⌘K")).toBeInTheDocument();
  });
});

describe("ThemePreviewCard", () => {
  it("renders radio cards for Light, Dark, and Dim modes and updates selection", () => {
    const onSelect = vi.fn();
    const modes: Array<{ mode: ThemePreviewMode; label: string }> = [
      { mode: "light", label: "Light" },
      { mode: "dark", label: "Dark" },
      { mode: "dim", label: "Dim" },
    ];

    render(
      <div role="radiogroup" aria-label="Appearance">
        {modes.map(({ mode, label }) => (
          <ThemePreviewCard
            key={mode}
            mode={mode}
            label={label}
            selected={mode === "dark"}
            onSelect={onSelect}
          />
        ))}
      </div>,
    );

    const light = screen.getByRole("radio", { name: "Light" });
    const dark = screen.getByRole("radio", { name: "Dark" });
    const dim = screen.getByRole("radio", { name: "Dim" });

    expect(light).toHaveAttribute("aria-checked", "false");
    expect(dark).toHaveAttribute("aria-checked", "true");
    expect(dim).toHaveAttribute("aria-checked", "false");

    fireEvent.click(dim);
    expect(onSelect).toHaveBeenCalledWith("dim");
  });
});
