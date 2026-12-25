import { act, renderHook } from "@testing-library/react";
import { expect, it } from "vitest";
import { sessionFor } from "../session/codeSession";
import { useWorkbenchState } from "./useWorkbenchState";

it("only updates the workbench when a field used by the frame changes", () => {
  const { store } = sessionFor({ projectId: "frame", worktreeId: "root", revision: "revision" });
  const { result } = renderHook(() => useWorkbenchState(store));
  const first = result.current;
  act(() => store.setState({ query: "term", expanded: ["src"], terminalId: "t" }));
  expect(result.current).toBe(first);
  act(() => store.setState({ width: first.width + 1 }));
  expect(result.current.width).toBe(first.width + 1);
});
