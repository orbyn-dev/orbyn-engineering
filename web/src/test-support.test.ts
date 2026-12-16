// @vitest-environment node
import { expect, it } from "vitest";
import { installMockFetch } from "./test-support";

it("serves the shell event stream as one that stays open and quiet, so no retry ever reads as a gap", async () => {
  installMockFetch();
  const controller = new AbortController();
  const response = await fetch("/api/shell/events", { signal: controller.signal });
  expect(response.status).toBe(200);
  const reader = response.body!.getReader();
  const first = await Promise.race([reader.read().then(() => "ended"), new Promise((done) => setTimeout(() => done("open"), 100))]);
  expect(first).toBe("open");
  controller.abort();
  await expect(reader.read()).rejects.toMatchObject({ name: "AbortError", message: "Aborted" });
});
