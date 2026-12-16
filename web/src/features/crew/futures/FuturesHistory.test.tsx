import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import { FuturesAction } from "./Futures";

afterEach(() => vi.restoreAllMocks());

it("jumps to decision history without running a preview or losing setup", async () => {
  const calls = vi.spyOn(client, "request").mockResolvedValueOnce({ enabled: true, experiments: [] }).mockResolvedValueOnce({ projectId: "p1", decisions: [] });
  const user = userEvent.setup();
  render(<FuturesAction projectId="p1" threadId="t1" />);
  await user.click(screen.getByRole("button", { name: "Explore consequences" }));
  await user.click(await screen.findByRole("button", { name: "Decision history" }));
  expect(screen.getByRole("heading", { name: "Project history" })).toHaveFocus();
  expect(screen.getByLabelText("Example")).toHaveTextContent("Workspace theme");
  expect(calls).toHaveBeenCalledTimes(2);
});
