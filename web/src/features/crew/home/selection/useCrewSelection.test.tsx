import { act, renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { BotSelectionView } from "../../../../generated/BotSelectionView";
import { useCrewSelection } from "./useCrewSelection";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

const view = (provider: string): BotSelectionView => ({
  record: null,
  resolved: { provider, options: {}, ambiguous: false, from_record: false },
});

describe("useCrewSelection scope and late-answer safety", () => {
  it("hides the old scope at once and ignores a late GET from the previous scope", async () => {
    const first = deferred<BotSelectionView>();
    const second = deferred<BotSelectionView>();
    const { result, rerender } = renderHook(
      ({ scope }) => useCrewSelection(scope, "chief", () => (scope === "project:a" ? first.promise : second.promise)),
      { initialProps: { scope: "project:a" } },
    );
    expect(result.current.views).toEqual({});

    rerender({ scope: "project:b" });
    expect(result.current.views).toEqual({});
    await act(async () => {
      first.resolve(view("claude"));
    });
    expect(result.current.views).toEqual({});

    await act(async () => {
      second.resolve(view("codex"));
    });
    await waitFor(() => expect(result.current.views.chief?.resolved.provider).toBe("codex"));
  });

  it("keeps a cleared view out even when its initial GET settles afterwards", async () => {
    const pending = deferred<BotSelectionView>();
    const { result } = renderHook(() => useCrewSelection("project:a", "chief", () => pending.promise));
    act(() => result.current.clearView("chief"));
    await act(async () => {
      pending.resolve(view("claude"));
    });
    expect(result.current.views).toEqual({});
  });

  it("keeps existing picks when a role is added inside the same scope", async () => {
    const first = deferred<BotSelectionView>();
    const second = deferred<BotSelectionView>();
    const load = vi.fn((id: string) => (id === "chief" ? first.promise : second.promise));
    const { result, rerender } = renderHook(
      ({ key }: { key: string }) => useCrewSelection("project:a", key, load),
      { initialProps: { key: "chief" } },
    );
    await act(async () => {
      first.resolve(view("claude"));
    });
    await waitFor(() => expect(result.current.views.chief?.resolved.provider).toBe("claude"));
    act(() => result.current.chooseEffort("chief", "high"));
    rerender({ key: "chief,build" });
    expect(result.current.efforts.chief).toBe("high");
    expect(result.current.views.chief?.resolved.provider).toBe("claude");
    await act(async () => {
      second.resolve(view("codex"));
    });
    await waitFor(() => expect(result.current.views.build?.resolved.provider).toBe("codex"));
    expect(result.current.efforts.chief).toBe("high");
    expect(result.current.views.chief?.resolved.provider).toBe("claude");
  });

  it("only accepts updateView for the scope that saved it", async () => {
    const first = deferred<BotSelectionView>();
    const second = deferred<BotSelectionView>();
    const { result, rerender } = renderHook(
      ({ scope }) => useCrewSelection(scope, "chief", () => (scope === "project:a" ? first.promise : second.promise)),
      { initialProps: { scope: "project:a" } },
    );
    await act(async () => {
      first.resolve(view("claude"));
    });
    await waitFor(() => expect(result.current.views.chief?.resolved.provider).toBe("claude"));
    act(() => result.current.updateView("project:b", "chief", view("codex")));
    expect(result.current.views.chief?.resolved.provider).toBe("claude");
    rerender({ scope: "project:b" });
    await act(async () => {
      second.resolve(view("codex"));
    });
    await waitFor(() => expect(result.current.views.chief?.resolved.provider).toBe("codex"));
    act(() => result.current.updateView("project:a", "chief", view("claude")));
    expect(result.current.views.chief?.resolved.provider).toBe("codex");
    act(() => result.current.updateView("project:b", "chief", view("gemini")));
    expect(result.current.views.chief?.resolved.provider).toBe("gemini");
  });
});