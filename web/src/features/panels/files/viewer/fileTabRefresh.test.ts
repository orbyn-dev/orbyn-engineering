import { act, renderHook } from "@testing-library/react";
import { expect, it } from "vitest";
import { noteFilesChanged, useFileTabRefresh } from "../../../../product/state/fileTabRefresh";

it("refreshes only matching open file tabs and forgets closed paths", () => {
  const checkout = { projectId: "app", cwd: "/task/lib", repoId: "lib" };
  const viewer = { ...checkout, cwd: "/task", repoFolder: "lib" };
  const tab = renderHook(() => useFileTabRefresh("a.ts", viewer));
  act(() => {
    noteFilesChanged(["a.ts"], { ...checkout, projectId: "different" });
    noteFilesChanged(["a.ts"], { ...checkout, cwd: "/other/lib" });
    noteFilesChanged(["a.ts"], { ...checkout, repoId: "other" });
    noteFilesChanged(["b.ts"], checkout);
  });
  expect(tab.result.current).toBe(0);
  act(() => noteFilesChanged(["a.ts", "a.ts"], checkout));
  expect(tab.result.current).toBe(1);
  tab.unmount();
  noteFilesChanged(["a.ts"], checkout);
  expect(renderHook(() => useFileTabRefresh("a.ts", viewer)).result.current).toBe(0);
});
