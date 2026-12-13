import { act, render, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { codeRun } from "../../../mock/codemode";
import * as api from "./api";
import { applyCodeRun, resetCodeRuns, useCodeRun } from "./useCodeRun";

beforeEach(() => {
  vi.useFakeTimers();
  resetCodeRuns();
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const complete = (id: string) => codeRun({ run_id: id, status: "completed", started_at: "" });

function Block({ id }: { id: string }) {
  const record = useCodeRun(id);
  return <span>{record?.status}</span>;
}

it("keeps no timers for 100 mounted completed blocks", () => {
  const ids = Array.from({ length: 100 }, (_, index) => String(index));
  for (const id of ids) applyCodeRun(complete(id));
  const read = vi.spyOn(api, "getCodeRun");
  const before = vi.getTimerCount();
  render(<>{ids.map((id) => <Block key={id} id={id} />)}</>);
  expect(vi.getTimerCount()).toBe(before);
  act(() => vi.advanceTimersByTime(60_000));
  expect(read).not.toHaveBeenCalled();
});

it("stops when a run settles but keeps a waiting approval current", async () => {
  const record = complete("run");
  const read = vi.spyOn(api, "getCodeRun").mockResolvedValue(record);
  const before = vi.getTimerCount();
  const view = renderHook((watch: boolean) => useCodeRun("run", watch), { initialProps: false });
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  expect(view.result.current).toEqual(record);
  expect(vi.getTimerCount()).toBe(before);
  view.rerender(true);
  await act(async () => { await vi.advanceTimersByTimeAsync(4000); });
  expect(read).toHaveBeenCalledTimes(4);
  view.rerender(false);
  expect(vi.getTimerCount()).toBe(before);
});

it("releases the timer when a run cannot be found", async () => {
  const read = vi.spyOn(api, "getCodeRun").mockResolvedValue(null);
  const before = vi.getTimerCount();
  renderHook(() => useCodeRun("gone"));
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  expect(vi.getTimerCount()).toBe(before);
  expect(read).toHaveBeenCalledTimes(1);
});

it.each([true, false])("only the approval keeps polling a shared settled run (approval first: %s)", async (approvalFirst) => {
  const read = vi.spyOn(api, "getCodeRun").mockResolvedValue(complete("shared"));
  const before = vi.getTimerCount();
  const first = renderHook(() => useCodeRun("shared", approvalFirst));
  const second = renderHook(() => useCodeRun("shared", !approvalFirst));
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  expect(read).toHaveBeenCalledTimes(1);
  expect(vi.getTimerCount()).toBe(before + 1);
  const approval = approvalFirst ? first : second;
  const block = approvalFirst ? second : first;
  await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
  expect(read).toHaveBeenCalledTimes(2);
  approval.unmount();
  expect(vi.getTimerCount()).toBe(before);
  expect(block.result.current?.status).toBe("completed");
});
