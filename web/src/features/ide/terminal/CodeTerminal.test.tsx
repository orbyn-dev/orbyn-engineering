import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { CodeRoot } from "../api";
import { CodeTerminal } from "./CodeTerminal";

const shells = ["one", "two"];
const connections: string[] = [];
vi.mock("../api", () => ({
  checkoutApi: (root: CodeRoot) => ({
    terminals: async () => shells.map(id => ({ id, title: id, alive: true })),
    socketUrl: (id: string) => root.projectId + "/" + id,
  }),
  personKeyProtocols: async () => [],
}));
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    options = {};
    loadAddon() {}
    open() {}
    onData() {}
    dispose() {}
  },
}));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class { fit() {} } }));

beforeEach(() => {
  connections.length = 0;
  shells.splice(0, shells.length, "one", "two");
  vi.stubGlobal("WebSocket", class {
    constructor(url: string) { connections.push(url); }
    close() {}
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const terminal = (root: CodeRoot) => <CodeTerminal root={root} onClose={() => {}} />;

it("reconnects only the selected shell when returning to a Code checkout", async () => {
  const a = { projectId: "a", worktreeId: "main", revision: "rev" };
  const view = render(terminal(a));
  const active = () => screen.getByRole("combobox", { name: "Active terminal" });
  await waitFor(() => expect(connections).toEqual(["a/one"]));
  fireEvent.change(active(), { target: { value: "two" } });
  await waitFor(() => expect(connections.at(-1)).toBe("a/two"));

  view.rerender(terminal({ ...a, projectId: "b" }));
  await waitFor(() => expect(connections.at(-1)).toBe("b/one"));
  expect(active()).toHaveValue("one");
  view.rerender(terminal(a));
  expect(await screen.findByRole("combobox", { name: "Active terminal" })).toHaveValue("two");
  await waitFor(() => expect(connections).toEqual(["a/one", "a/two", "b/one", "a/two"]));
});

it("isolates a replacement checkout and forgets a missing shell after falling back", async () => {
  const root = { projectId: "project", worktreeId: "main", revision: "first" };
  const view = render(terminal(root));
  const active = () => screen.findByRole("combobox", { name: "Active terminal" });
  fireEvent.change(await active(), { target: { value: "two" } });
  view.rerender(terminal({ ...root, revision: "replacement" }));
  expect(await active()).toHaveValue("one");

  shells.splice(0, shells.length, "three");
  view.rerender(terminal(root));
  expect(await active()).toHaveValue("three");
  view.unmount();
  shells.unshift("two");
  render(terminal(root));
  expect(await active()).toHaveValue("three");
});
