import { afterEach, expect, it, vi } from "vitest";
import { useConnection } from "../../product/state/connection";
import { clearChatHints, readChatHint } from "./chatHints";
import { request } from "./transport";

const query = (read: () => Promise<number>, key = "a", fresh = false) =>
  readChatHint(key, read, (value) => value === 0, () => 0, undefined, fresh);

afterEach(() => { vi.restoreAllMocks(); sessionStorage.removeItem("orbyn.token"); });

it("keeps empty hints only within one session, scope and short time window", async () => {
  const now = vi.spyOn(Date, "now").mockReturnValue(1000);
  const read = vi.fn(async () => 0);
  await query(read);
  await query(read);
  expect(read).toHaveBeenCalledTimes(1);
  await query(read, "b");
  sessionStorage.setItem("orbyn.token", "test-user");
  await query(read);
  now.mockReturnValue(9000);
  await query(read);
  await query(read, "a", true);
  expect(read).toHaveBeenCalledTimes(5);
});

it("does not cache positive activity, rejected reads or older empty reads that settle last", async () => {
  let resolve!: (n: number) => void;
  const later = query(() => new Promise<number>((done) => { resolve = done; }));
  const active = vi.fn(async () => 1);
  await query(active);
  resolve(0);
  await later;
  await query(active);
  expect(active).toHaveBeenCalledTimes(2);
  await expect(query(async () => { throw new Error("offline"); })).rejects.toThrow("offline");
  await query(active);
  expect(active).toHaveBeenCalledTimes(3);
});

it("invalidates on writes, reconnects and data changes, even with a read in flight", async () => {
  vi.spyOn(globalThis, "fetch").mockImplementation(async () => Response.json({}));
  const empty = vi.fn(async () => 0);
  await query(empty);
  await request("POST", "/api/threads/t/terminals");
  await query(empty);
  useConnection.setState({ serviceDown: true });
  useConnection.setState({ serviceDown: false });
  await query(empty);
  const pending = query(empty, "b");
  clearChatHints();
  await pending;
  await query(empty, "b");
  expect(empty).toHaveBeenCalledTimes(5);
});
