import { act, renderHook } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { useStreamingText } from "./useStreamingText";

it("publishes the latest append on schedule and flushes replacements and completion", () => {
  vi.useFakeTimers();
  try {
    const text = "a".repeat(3000);
    const view = renderHook(([value, live]: [string, boolean]) => useStreamingText(value, live), {
      initialProps: [text, true] as [string, boolean],
    });
    view.rerender([text + "b", true]);
    act(() => vi.advanceTimersByTime(60));
    view.rerender([text + "bc", true]);
    expect(view.result.current).toBe(text);
    act(() => vi.advanceTimersByTime(20));
    expect(view.result.current).toBe(text + "bc");
    view.rerender([text + "bcd", false]);
    expect(view.result.current).toBe(text + "bcd");
    view.rerender(["other" + text, true]);
    expect(view.result.current).toBe("other" + text);
  } finally {
    vi.useRealTimers();
  }
});
