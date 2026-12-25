import { render, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import { installMockFetch } from "../../test-support";
import { App } from "../App";

afterEach(() => {
  sessionStorage.removeItem("orbyn.token");
  vi.restoreAllMocks();
});

it.each([true, false])("only overlaps workspace reads for a token launch (%s)", async (authenticated) => {
  installMockFetch();
  if (authenticated) sessionStorage.setItem("orbyn.token", "local-test");
  const info = vi.spyOn(api, "info").mockImplementation(() => new Promise(() => {}));
  const projects = vi.spyOn(api, "projects");
  const threads = vi.spyOn(api, "allThreads");
  const engines = vi.spyOn(api, "engines");
  render(<App />);
  await waitFor(() => expect(info).toHaveBeenCalled());
  for (const read of [projects, threads, engines]) expect(read).toHaveBeenCalledTimes(authenticated ? 1 : 0);
});
