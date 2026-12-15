import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { NeedsList } from "../NeedsYou";
import type { NeedsItem } from "../model";

const decision = (id: string): NeedsItem => ({
  id, ref: id, title: id, from: "Builder", kind: "approval",
  risk: null, cost: null, since: null, undo: null,
  actions: [{ key: "approve", label: "Approve", primary: true }],
});

it.each([true, false])("focuses the next decision, never its approval button (narrow %s)", (narrow) => {
  const show = (ids: string[]) => <NeedsList items={ids.map(decision)} narrow={narrow} handlers={{ act() {} }} />;
  const list = render(show(["one", "two", "three"]));
  screen.getByRole("button", { name: "Approve: two" }).focus();
  list.rerender(show(["one", "three"]));
  expect(document.activeElement).toHaveAttribute("data-request-id", "three");
  expect(screen.getByRole("button", { name: "Approve: three" })).not.toHaveFocus();
});
