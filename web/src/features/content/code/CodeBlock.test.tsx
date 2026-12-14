import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { CodeBlock } from "./CodeBlock";

vi.mock("./codeHighlight", () => ({
  highlight: async (code: string) => code.split("\n").map((line) => [{ content: line, color: "#c678dd" }]),
}));

const code = [
  "export function after(req) {",
  "  const next = req.query.next",
  '  if (!next) return "/"',
  "  return url.pathname + url.search",
  "}",
].join("\n");

it("x-chat-code: a fenced block shows its language, wrap and Copy code controls, highlighted tokens, and Copied after copying", async () => {
  const user = userEvent.setup();
  const { container } = render(<CodeBlock code={code} lang="typescript" />);
  expect(screen.getByText("typescript")).toBeVisible();
  const wrap = screen.getByRole("button", { name: "Enable line wrap" });
  expect(wrap).toHaveAttribute("aria-pressed", "false");
  await user.click(wrap);
  expect(screen.getByRole("button", { name: "Disable line wrap" })).toHaveAttribute("aria-pressed", "true");

  // Highlighted tokens arrive after the short debounce.
  await waitFor(() => expect(container.querySelector("code span span")).not.toBeNull());
  expect(container.querySelector("pre")?.textContent).toBe(code);

  await user.click(screen.getByRole("button", { name: "Copy code" }));
  expect(await navigator.clipboard.readText()).toBe(code);
  expect(await screen.findByRole("button", { name: "Copied" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Copy code" })).toBeNull();
  await waitFor(() => expect(screen.getByRole("button", { name: "Copy code" })).toBeVisible(), { timeout: 3000 });
});
