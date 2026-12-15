import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { createIssuesMock } from "../../../../mock/issues";
import { setIssuesApi } from "../api";
import { resetIssueLinks, useCachedThreadIssues, useThreadIssues } from "./links";

afterEach(() => { resetIssueLinks(); setIssuesApi(null); });

it("surfaces a failed shared issue read without polling and can retry it explicitly", async () => {
  const mock = createIssuesMock();
  const links = vi.spyOn(mock, "links").mockRejectedValueOnce(new Error("Offline")).mockResolvedValueOnce({});
  setIssuesApi(mock);
  const cached = renderHook(() => useCachedThreadIssues("t"));
  expect(links).not.toHaveBeenCalled();
  renderHook(() => useThreadIssues("t"));
  await waitFor(() => expect(cached.result.current.failed).toBe(true));
  expect(links).toHaveBeenCalledTimes(1);
  await act(async () => { await cached.result.current.retry(); });
  expect(links).toHaveBeenCalledTimes(2);
  expect(cached.result.current.failed).toBe(false);
});
