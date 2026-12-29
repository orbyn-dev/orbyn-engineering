import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../api/types";
import { DraftProjectPicker } from "./DraftProjectPicker";

const project = (id: string, name: string): Project => ({
  id,
  name,
  path: `/code/${name.toLowerCase()}`,
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
});

const alpha = project("p1", "Alpha");
const beta = project("p2", "Beta");

const anchor = (left = 400, width = 120, bottom = 120): DOMRect =>
  ({ left, width, bottom, right: left + width, top: bottom - 20, height: 20, x: left, y: bottom - 20, toJSON: () => ({}) }) as DOMRect;

const option = (name: string) => screen.getByRole("option", { name });

function setup(projects: readonly Project[] = [alpha, beta], current = "p1") {
  const onPick = vi.fn();
  const onAdd = vi.fn();
  const onClose = vi.fn();
  const view = render(
    <DraftProjectPicker
      projects={projects}
      current={current}
      anchor={anchor()}
      onPick={onPick}
      onAdd={onAdd}
      onClose={onClose}
    />,
  );
  return { view, onPick, onAdd, onClose, input: screen.getByRole("combobox", { name: "Search projects" }) };
}

describe("DraftProjectPicker", () => {
  beforeEach(() => {
    Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: 1024 });
    Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: 768 });
  });

  it("lists every project, marks the current one, and puts the popup under its anchor", () => {
    const { view } = setup();
    const input = screen.getByRole("combobox", { name: "Search projects" });
    expect(input).toHaveFocus();
    expect(input).toHaveAttribute("aria-expanded", "true");
    expect(input).toHaveAttribute("aria-autocomplete", "list");
    const listbox = screen.getByRole("listbox", { name: "Projects" });
    expect(listbox).toBeVisible();
    expect(input).toHaveAttribute("aria-controls", listbox.id);
    expect(screen.getAllByRole("option")).toHaveLength(3);
    expect(option("Alpha")).toHaveAttribute("aria-selected", "true");
    expect(option("Beta")).toHaveAttribute("aria-selected", "false");
    expect(option("Add project")).toHaveAttribute("aria-selected", "false");
    const popup = view.container.querySelector<HTMLElement>(".hero-picker");
    expect(popup?.style.left).toBe("316px");
    expect(popup?.style.top).toBe("124px");
  });

  it("keeps itself inside a narrow window", () => {
    Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: 300 });
    const view = render(
      <DraftProjectPicker projects={[alpha]} current="p1" anchor={anchor(900, 100, 40)} onPick={() => undefined} onAdd={() => undefined} onClose={() => undefined} />,
    );
    expect(view.container.querySelector<HTMLElement>(".hero-picker")?.style.left).toBe("8px");
  });

  it("clamps popup top on short viewports", () => {
    Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: 360 });
    const first = render(
      <DraftProjectPicker projects={[alpha]} current="p1" anchor={anchor(400, 120, 320)} onPick={() => undefined} onAdd={() => undefined} onClose={() => undefined} />,
    );
    expect(first.container.querySelector<HTMLElement>(".hero-picker")?.style.top).toBe("32px");
    first.unmount();

    Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: 260 });
    const second = render(
      <DraftProjectPicker projects={[alpha]} current="p1" anchor={anchor(400, 120, 220)} onPick={() => undefined} onAdd={() => undefined} onClose={() => undefined} />,
    );
    expect(second.container.querySelector<HTMLElement>(".hero-picker")?.style.top).toBe("8px");
  });

  it("filters case-insensitively and keeps Add project last, saying when nothing matches", () => {
    setup();
    const input = screen.getByRole("combobox", { name: "Search projects" });
    fireEvent.change(input, { target: { value: "  BET  " } });
    expect(option("Beta")).toBeVisible();
    expect(screen.queryByRole("option", { name: "Alpha" })).toBeNull();
    expect(screen.queryByRole("option", { name: "All projects" })).toBeNull();
    expect(screen.getAllByRole("option")).toHaveLength(2);

    fireEvent.change(input, { target: { value: "nothing" } });
    expect(screen.getByText("No matching projects.")).toBeVisible();
    expect(screen.getAllByRole("option")).toHaveLength(1);
    expect(option("Add project")).toBeVisible();
  });

  it("distinguishes matching names by path, including for keyboard selection", () => {
    const copy = { ...beta, name: alpha.name, path: "/work/second/alpha" };
    const { input, onPick } = setup([alpha, copy]);
    expect(screen.getAllByRole("option", { name: "Alpha" })[1]).toHaveAccessibleDescription(copy.path);
    fireEvent.change(input, { target: { value: "second/alpha" } });
    expect(input).toHaveAttribute("aria-activedescendant", option("Alpha").id);
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onPick).toHaveBeenCalledWith(copy);
  });

  it("moves the active row with the arrows and wraps around", () => {
    const { input } = setup();
    expect(option("Alpha")).toHaveAttribute("data-active", "true");
    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(option("Add project")).toHaveAttribute("data-active", "true");
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(option("Alpha")).toHaveAttribute("data-active", "true");
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(option("Beta")).toHaveAttribute("data-active", "true");
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(option("Add project")).toHaveAttribute("data-active", "true");
    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(option("Beta")).toHaveAttribute("data-active", "true");
  });

  it("picks a project with Enter and closes, but only closes on the current project", () => {
    const first = setup();
    fireEvent.keyDown(first.input, { key: "ArrowDown" });
    fireEvent.keyDown(first.input, { key: "Enter" });
    expect(first.onPick).toHaveBeenCalledTimes(1);
    expect(first.onPick).toHaveBeenCalledWith(beta);
    expect(first.onAdd).not.toHaveBeenCalled();
    expect(first.onClose).toHaveBeenCalledTimes(1);
    first.view.unmount();

    const second = setup();
    fireEvent.keyDown(second.input, { key: "Enter" });
    expect(second.onPick).not.toHaveBeenCalled();
    expect(second.onAdd).not.toHaveBeenCalled();
    expect(second.onClose).toHaveBeenCalledTimes(1);
  });

  it("adds a project with Enter on the last row", () => {
    const { input, onAdd, onPick, onClose } = setup();
    fireEvent.keyDown(input, { key: "ArrowUp" });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onAdd).toHaveBeenCalledTimes(1);
    expect(onPick).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("picks with the pointer too, and points the active row at the pointer", () => {
    const first = setup();
    fireEvent.pointerEnter(option("Beta"));
    expect(option("Beta")).toHaveAttribute("data-active", "true");
    fireEvent.click(option("Beta"));
    expect(first.onPick).toHaveBeenCalledWith(beta);
    expect(first.onClose).toHaveBeenCalledTimes(1);
    first.view.unmount();

    const second = setup();
    fireEvent.click(option("Add project"));
    expect(second.onAdd).toHaveBeenCalledTimes(1);
    expect(second.onPick).not.toHaveBeenCalled();
    expect(second.onClose).toHaveBeenCalledTimes(1);
  });

  it("has only Add project when the project list is empty", () => {
    setup([], "");
    expect(screen.getAllByRole("option")).toHaveLength(1);
    expect(option("Add project")).toBeVisible();
    fireEvent.change(screen.getByRole("combobox", { name: "Search projects" }), { target: { value: "x" } });
    expect(screen.getByText("No matching projects.")).toBeVisible();
  });

  it("closes on Escape", () => {
    const { input, onClose } = setup();
    fireEvent.keyDown(input, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
