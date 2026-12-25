import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, expect, it } from "vitest";
import { resetTrail, useNavHistory } from "./navHistory";

const follow = async (hash: string) => {
  await act(async () => {
    window.location.hash = hash;
    window.dispatchEvent(new HashChangeEvent("hashchange"));
    await Promise.resolve();
    await Promise.resolve();
  });
};

beforeEach(() => resetTrail());

it("steps along the trail, and following a link to an address already seen is a new place, not Back", async () => {
  const { result } = renderHook(() => useNavHistory());
  expect(result.current).toEqual({ back: false, forward: false });
  await follow("#/a");
  await follow("#/b");
  expect(result.current).toEqual({ back: true, forward: false });
  await follow("#/a");
  expect(result.current).toEqual({ back: true, forward: false });
  act(() => window.history.back());
  await waitFor(() => expect(result.current).toEqual({ back: true, forward: true }));
  act(() => window.history.back());
  await waitFor(() => expect(result.current).toEqual({ back: true, forward: true }));
  await follow("#/c");
  expect(result.current).toEqual({ back: true, forward: false });
});
