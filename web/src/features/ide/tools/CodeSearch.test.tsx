import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { SearchTool } from "./CodeTools";
import { FilePicker } from "./FilePicker";
import { sessionFor } from "../session/codeSession";

const search = vi.hoisted(() => vi.fn());
vi.mock("../api", () => ({ checkoutApi: () => ({ search }) }));

it("cancels superseded searches and labels a partial search even with zero hits", async () => {
  const session = sessionFor({ projectId: "partial-search", worktreeId: "main", revision: "r" });
  search.mockImplementationOnce(() => new Promise(() => {}))
    .mockResolvedValueOnce({ hits: [], truncated: true });
  render(<SearchTool session={session} locked={false} reveal={vi.fn()} />);
  const find = screen.getByLabelText("Find in files");
  fireEvent.change(find, { target: { value: "first" } });
  await waitFor(() => expect(search).toHaveBeenCalledWith("first", true, expect.any(AbortSignal)));
  const first = search.mock.calls[0]![2] as AbortSignal;
  fireEvent.change(find, { target: { value: "second" } });
  expect(first.aborted).toBe(true);
  expect(await screen.findByText(/Partial results · 0 matching lines/)).toBeVisible();
});

it("shows usable partial file results without claiming the list is complete", async () => {
  const session = sessionFor({ projectId: "partial-picker", worktreeId: "main", revision: "r" });
  search.mockResolvedValueOnce({ hits: [{ path: "file.rs", text: "", line: 0 }], truncated: true });
  render(<FilePicker session={session} close={vi.fn()} reveal={vi.fn()} />);
  const input = screen.getByRole("combobox", { name: "Quick open" });
  expect(input).toHaveAttribute("aria-autocomplete", "list");
  expect(input).toHaveAttribute("aria-expanded", "true");
  expect(input).toHaveAttribute("aria-controls", screen.getByRole("listbox", { name: "Quick open" }).id);
  fireEvent.change(input, { target: { value: "file" } });
  const option = await screen.findByRole("option", { name: "file.rs" });
  expect(option).toBeEnabled();
  expect(option).toHaveAttribute("aria-selected", "true");
  expect(input).toHaveAttribute("aria-activedescendant", option.id);
  expect(screen.getByRole("status")).toHaveTextContent("Partial results");
  expect(screen.queryByText("No matches")).toBeNull();
});
