import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import * as onboardingApi from "../api";
import { useDefaultEngine } from "../useDefaultEngine";

describe("useDefaultEngine", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("surfaces load failures and allows retry to recover loaded state", async () => {
    const query = vi.spyOn(onboardingApi, "queryPreferences")
      .mockRejectedValueOnce(new ApiFailure("unavailable", "Preferences service unavailable", 503))
      .mockResolvedValueOnce({
        catalog: { version: "v1" },
        rows: [
          { key: "default_engine", value: "claude", revision: "r1" },
          { key: "default_model", value: "", revision: "r2" },
          { key: "default_effort", value: "", revision: "r3" },
          { key: "default_model_options", value: {}, revision: "r4" },
        ],
      } as Awaited<ReturnType<typeof onboardingApi.queryPreferences>>);

    const { result } = renderHook(() => useDefaultEngine());

    await waitFor(() => expect(result.current.error?.message).toBe("Preferences service unavailable"));
    expect(result.current.loaded).toBe(false);

    act(() => {
      result.current.retry();
    });

    await waitFor(() => expect(result.current.loaded).toBe(true));
    expect(result.current.error).toBeNull();
    expect(result.current.engine).toBe("claude");
    expect(query).toHaveBeenCalledTimes(2);
  });
});
