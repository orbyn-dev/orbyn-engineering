import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { viewportBounds } from "../usePopover";
import { ContextMenu, type ContextMenuPosition, type ContextMenuSection } from "./ContextMenu";

const origW = window.innerWidth, origH = window.innerHeight;
const origDescs = (["offsetWidth", "offsetHeight", "scrollHeight"] as const).map(
  (k) => [k, Object.getOwnPropertyDescriptor(HTMLElement.prototype, k)] as const,
);

function setViewport(width: number, height: number, zoom = "") {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: height });
  if (zoom) document.documentElement.style.setProperty("zoom", zoom);
  else document.documentElement.style.removeProperty("zoom");
}

function mockMenuGeometry({ naturalWidth, naturalHeight, getAnchorRect }: {
  naturalWidth: number;
  naturalHeight: number;
  getAnchorRect?: () => DOMRect;
}) {
  const px = (v: string) => (v ? Number.parseFloat(v) : Number.NaN);
  const wFor = (el: HTMLElement) => {
    const left = px(el.style.left), maxW = px(el.style.maxWidth);
    const shrinkCap = Number.isFinite(left) && left > 0 ? Math.max(0, viewportBounds().width - left) : naturalWidth;
    return Math.min(naturalWidth, shrinkCap, Number.isFinite(maxW) ? maxW : naturalWidth);
  };
  const hFor = (el: HTMLElement) => (Number.isFinite(px(el.style.maxHeight)) ? Math.min(naturalHeight, px(el.style.maxHeight)) : naturalHeight);
  const isMenu = (el: HTMLElement) => el.classList.contains("native-context-menu");

  Object.defineProperty(HTMLElement.prototype, "offsetWidth", { configurable: true, get() { return isMenu(this as HTMLElement) ? wFor(this as HTMLElement) : 0; } });
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get() { return isMenu(this as HTMLElement) ? hFor(this as HTMLElement) : 0; } });
  Object.defineProperty(HTMLElement.prototype, "scrollHeight", { configurable: true, get() { return isMenu(this as HTMLElement) ? naturalHeight : 0; } });
  return vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const { scale } = viewportBounds();
    if (isMenu(this)) return new DOMRect(Number.parseFloat(this.style.left || "0") * scale, Number.parseFloat(this.style.top || "0") * scale, wFor(this) * scale, hFor(this) * scale);
    return this.dataset.testAnchor === "true" && getAnchorRect ? getAnchorRect() : new DOMRect(0, 0, 0, 0);
  });
}

function AnchoredHarness({ label, ariaLabel, sections, onKeyDown }: {
  label: string; ariaLabel: string; sections: ContextMenuSection[]; onKeyDown?: () => void;
}) {
  const anchor = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  return (
    <div onKeyDown={onKeyDown}>
      <button ref={anchor} type="button" data-test-anchor="true" onClick={() => setOpen(true)}>{label}</button>
      <ContextMenu open={open} anchorRef={anchor} ariaLabel={ariaLabel} sections={sections} onClose={() => setOpen(false)} />
    </div>
  );
}

const expectWithin = (rect: DOMRect, vw: number, vh: number, margin: number) => {
  expect(rect.left).toBeGreaterThanOrEqual(margin - 0.01);
  expect(rect.right).toBeLessThanOrEqual(vw - margin + 0.01);
  expect(rect.top).toBeGreaterThanOrEqual(margin - 0.01);
  expect(rect.bottom).toBeLessThanOrEqual(vh - margin + 0.01);
};

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  setViewport(origW, origH, "");
  for (const [key, desc] of origDescs) {
    if (desc) Object.defineProperty(HTMLElement.prototype, key, desc);
    else Reflect.deleteProperty(HTMLElement.prototype, key);
  }
});

describe("ContextMenu", () => {
  it("keeps an anchored menu inside its open dialog for pointer and keyboard selection", () => {
    const choose = vi.fn();
    function Picker() {
      const anchor = useRef<HTMLButtonElement>(null);
      const [open, setOpen] = useState(false);
      return (
        <dialog open aria-label="Switch branch">
          <button ref={anchor} onClick={() => setOpen(true)}>Choose repository</button>
          <ContextMenu open={open} anchorRef={anchor} ariaLabel="Repository" onClose={() => setOpen(false)}
            sections={[{ items: [{ id: "secondary", label: "Second repo", onSelect: choose }] }]} />
        </dialog>
      );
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

  it("flips above and clamps right-edge anchored menus in scaled viewportBounds at zoom 1.25", () => {
    setViewport(1000, 700, "1.25");
    const anchorRect = new DOMRect(900, 620, 60, 40);
    mockMenuGeometry({ naturalWidth: 240, naturalHeight: 160, getAnchorRect: () => anchorRect });
    render(<AnchoredHarness label="Repository" ariaLabel="Repository" sections={[{ items: [{ id: "repo", label: "orbyn-engineering", onSelect: vi.fn() }] }]} />);
    fireEvent.click(screen.getByRole("button", { name: "Repository" }));
    const menu = screen.getByRole("menu", { name: "Repository" });
    expect(menu.style.left).toBe("552px");
    expect(menu.style.top).toBe("330px");
    const rect = menu.getBoundingClientRect();
    expectWithin(rect, 1000, 700, 10);
    expect(rect.bottom).toBeLessThanOrEqual(anchorRect.top);
  });

  it("converts pointer position coordinates by zoom scale and clamps to viewportBounds at zoom 1.25", () => {
    setViewport(1000, 700, "1.25");
    mockMenuGeometry({ naturalWidth: 240, naturalHeight: 160 });
    const PointerHarness = ({ pos }: { pos: ContextMenuPosition }) => (
      <ContextMenu open position={pos} ariaLabel="Editor" onClose={vi.fn()} sections={[{ items: [{ id: "copy", label: "Copy", onSelect: vi.fn() }] }]} />
    );

    const interior = render(<PointerHarness pos={{ x: 250, y: 125 }} />);
    expect(screen.getByRole("menu", { name: "Editor" }).style.left).toBe("200px");
    expect(screen.getByRole("menu", { name: "Editor" }).style.top).toBe("100px");
    interior.unmount();

    render(<PointerHarness pos={{ x: 960, y: 660 }} />);
    const clampedMenu = screen.getByRole("menu", { name: "Editor" });
    expect(clampedMenu.style.left).toBe("552px");
    expect(clampedMenu.style.top).toBe("392px");
    expectWithin(clampedMenu.getBoundingClientRect(), 1000, 700, 10);
  });

  it("repositions independently of prior left and clamps maxWidth/maxHeight on window resize", () => {
    setViewport(1000, 700, "1.25");
    let anchorRect = new DOMRect(900, 100, 80, 30);
    mockMenuGeometry({ naturalWidth: 340, naturalHeight: 400, getAnchorRect: () => anchorRect });
    render(<AnchoredHarness label="Git actions" ariaLabel="Git menu" sections={[{ items: [{ id: "push", label: "Push", onSelect: vi.fn() }] }]} />);
    fireEvent.click(screen.getByRole("button", { name: "Git actions" }));
    const menu = screen.getByRole("menu", { name: "Git menu" });
    expect(menu.style.left).toBe("452px");
    expect(menu.style.top).toBe("110px");

    setViewport(600, 700, "1.25");
    fireEvent(window, new Event("resize"));
    expect(menu.style.left).toBe("132px");
    fireEvent(window, new Event("resize"));
    expect(menu.style.left).toBe("132px");

    setViewport(400, 300, "1.25");
    anchorRect = new DOMRect(300, 240, 80, 30);
    fireEvent(window, new Event("resize"));
    expect(screen.getByRole("menu", { name: "Git menu" })).toBe(menu);
    expect(menu.style.maxWidth).toBe("304px");
    expect(menu.style.maxHeight).toBe("178px");
    expect(menu.style.top).toBe("8px");
    expectWithin(menu.getBoundingClientRect(), 400, 300, 10);
  });

  it("focuses the menu container when all items are disabled, contains Arrow/Home/End keys, and closes on Escape", () => {
    const parentKeyDown = vi.fn();
    const makeSections = (allDisabled: boolean): ContextMenuSection[] => [{
      id: "git",
      items: [
        { id: "commit", label: "Commit…", disabled: true, onSelect: vi.fn() },
        { id: "push", label: "Push", disabled: allDisabled, onSelect: vi.fn() },
        { id: "merge", label: "Merge…", disabled: true, onSelect: vi.fn() },
        { id: "pr", label: "Create pull request…", disabled: allDisabled, onSelect: vi.fn() },
      ],
    }];

    const disabledView = render(<AnchoredHarness label="Git actions" ariaLabel="Git menu" sections={makeSections(true)} onKeyDown={parentKeyDown} />);
    const trigger = screen.getByRole("button", { name: "Git actions" });
    fireEvent.click(trigger);
    const menu = screen.getByRole("menu", { name: "Git menu" });
    expect(menu).toHaveAttribute("tabindex", "-1");
    expect(menu).toHaveFocus();
    for (const key of ["ArrowDown", "ArrowUp", "Home", "End"]) {
      fireEvent.keyDown(menu, { key });
      expect(menu).toHaveFocus();
    }
    expect(parentKeyDown).not.toHaveBeenCalled();
    fireEvent.keyDown(menu, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(trigger).toHaveFocus();
    disabledView.unmount();

    render(<AnchoredHarness label="Git actions" ariaLabel="Git menu" sections={makeSections(false)} onKeyDown={parentKeyDown} />);
    fireEvent.click(screen.getByRole("button", { name: "Git actions" }));
    const pushItem = screen.getByRole("menuitem", { name: "Push" });
    const prItem = screen.getByRole("menuitem", { name: "Create pull request…" });
    expect(pushItem).toHaveFocus();
    fireEvent.keyDown(pushItem, { key: "ArrowDown" });
    expect(prItem).toHaveFocus();
    fireEvent.keyDown(prItem, { key: "ArrowUp" });
    expect(pushItem).toHaveFocus();
    expect(parentKeyDown).not.toHaveBeenCalled();
  });

  it("bounds .native-context-menu width/height to --ui-scale and wraps long labels without pushing shortcuts off-screen", () => {
    const css = readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), "native.css"), "utf8");
    const rule = (sel: string) => new RegExp(`${sel}\\s*\\{([^}]*)\\}`).exec(css)?.[1] ?? "";
    const menuRule = rule("\\.native-context-menu");
    expect(menuRule).toContain("box-sizing: border-box;");
    expect(menuRule).toContain("width: max-content;");
    expect(menuRule).toContain("max-width: calc((100vw / var(--ui-scale, 1)) - 16px);");
    expect(menuRule).toContain("max-height: calc((100dvh / var(--ui-scale, 1)) - 16px);");
    expect(menuRule).toContain("overflow-y: auto;");
    expect(rule("\\.native-context-divider")).toContain("flex: 0 0 auto;");
    expect(rule("\\.native-context-heading")).toContain("flex: 0 0 auto;");
    expect(rule("\\.native-context-item")).toContain("min-width: 0;");
    expect(rule("\\.native-context-item")).toContain("max-width: 100%;");
    expect(css).toMatch(/\.native-context-item:focus-visible\s*\{[^}]*outline:\s*2px solid var\(--color-focus\);\s*outline-offset:\s*-2px;/);
    expect(rule("\\.native-context-label")).toContain("white-space: normal;");
    expect(rule("\\.native-context-label")).toContain("overflow-wrap: anywhere;");
    expect(rule("\\.native-context-shortcut")).toContain("flex: 0 0 auto;");
    expect(rule("\\.native-context-shortcut")).toContain("white-space: nowrap;");
  });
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
