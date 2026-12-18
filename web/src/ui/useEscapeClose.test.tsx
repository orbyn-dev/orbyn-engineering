import { fireEvent, render } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { useEscapeClose } from "./useEscapeClose";

function Layer({ onClose }: { onClose(): void }) {
  useEscapeClose(true, onClose, () => null);
  return null;
}

it("closes on Escape while a menu is fading out, but not while one is live", () => {
  const onClose = vi.fn();
  render(<Layer onClose={onClose} />);
  const menu = document.body.appendChild(document.createElement("div"));
  menu.setAttribute("data-menu-root", "");
  fireEvent.keyDown(document.body, { key: "Escape" });
  expect(onClose).not.toHaveBeenCalled();
  menu.setAttribute("data-closing", "");
  menu.setAttribute("inert", "");
  fireEvent.keyDown(document.body, { key: "Escape" });
  expect(onClose).toHaveBeenCalledTimes(1);
  menu.remove();
});

it("resolves the latest trigger callback at Escape time instead of using a stale capture", () => {
  const first = document.body.appendChild(document.createElement("button"));
  const second = document.body.appendChild(document.createElement("button"));
  let current = first;
  const onClose = vi.fn();
  render(<LayerWithTrigger onClose={onClose} trigger={() => current} />);
  current = second;
  fireEvent.keyDown(document.body, { key: "Escape" });
  expect(onClose).toHaveBeenCalledTimes(1);
  expect(document.activeElement).toBe(second);
  first.remove();
  second.remove();
});

function LayerWithTrigger({ onClose, trigger }: { onClose(): void; trigger(): HTMLElement | null }) {
  useEscapeClose(true, onClose, trigger);
  return null;
}
