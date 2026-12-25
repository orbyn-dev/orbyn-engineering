import { act, renderHook } from "@testing-library/react";
import { expect, it } from "vitest";
import type { Thread } from "../../../api/types";
import { useProjectThreads } from "./projectThreads";
import { useWorkspace } from "../workspace";

it("keeps scoped rows stable until a selected project's threads change", () => {
  const a = { id: "a", project_id: "one" } as Thread;
  const b = { id: "b", project_id: "two" } as Thread;
  useWorkspace.setState({ threads: { a, b } });
  const { result, rerender } = renderHook(({ filter }: { filter: string | string[] }) => useProjectThreads(filter), {
    initialProps: { filter: ["one"] as string | string[] },
  });
  const initial = result.current;
  expect(initial).toEqual([a]);
  act(() => useWorkspace.getState().putThread({ ...b, title: "other" }));
  expect(result.current).toBe(initial);
  act(() => useWorkspace.getState().putThread({ ...a, title: "shown" }));
  expect(result.current[0]?.title).toBe("shown");
  rerender({ filter: "two" });
  expect(result.current[0]?.title).toBe("other");
  rerender({ filter: [] });
  expect(result.current).toHaveLength(2);
});
