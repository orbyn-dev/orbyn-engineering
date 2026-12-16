// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { useWorkspace } from "../../product/state/workspace";
import { loadAll } from "./loading";

/** One pass of `refreshAll`, held open until this test settles it: no test here waits on real time. */
interface Pass {
  quick: boolean;
  settle: () => void;
}

let passes: Pass[] = [];

const originalRefreshAll = useWorkspace.getState().refreshAll;

/** Lets the reactions a settled pass queued run, including the start of a follow-up pass. */
const drain = async () => {
  for (let turn = 0; turn < 4; turn++) await Promise.resolve();
};

describe("a load asked for while another is running", () => {
  beforeEach(() => {
    passes = [];
    useWorkspace.setState({
      refreshAll: (options) =>
        new Promise<void>((resolve) => {
          passes.push({ quick: options?.quick === true, settle: resolve });
        }),
    });
  });

  afterEach(async () => {
    // A failing assertion must not leave the next test joining a load this one never settled.
    for (let turn = 0; turn < 3; turn++) {
      for (const pass of passes) pass.settle();
      await drain();
    }
    useWorkspace.setState({ refreshAll: originalRefreshAll });
  });

  it("runs the quick read requested while a full load is in flight after that load", async () => {
    // A cold start or a slow box: the full load is still running when the window is woken for its one read.
    const full = loadAll();
    const read = loadAll(true);
    expect(passes.map((pass) => pass.quick)).toEqual([false]);

    passes[0]!.settle();
    await full;
    await drain();

    // The full load was asked for before the reading caller woke up, so its answer can already be stale.
    // The read must run instead of the caller being handed the load that was already in flight.
    expect(passes.map((pass) => pass.quick)).toEqual([false, true]);
    passes[1]!.settle();
    await read;
  });

  it("shares one follow-up among the callers that arrive during the running load", async () => {
    const full = loadAll();
    const first = loadAll(true);
    const second = loadAll(true);
    expect(first).toBe(second);

    passes[0]!.settle();
    await full;
    await drain();
    // Exactly one more pass: no caller starts a load of its own and no request is duplicated.
    expect(passes.map((pass) => pass.quick)).toEqual([false, true]);
    passes[1]!.settle();
    await Promise.all([full, first, second]);
  });

  it("joins a load of the same kind instead of starting a second one", async () => {
    const full = loadAll();
    const alsoFull = loadAll();
    expect(passes.map((pass) => pass.quick)).toEqual([false]);
    passes[0]!.settle();
    await Promise.all([full, alsoFull]);

    const quick = loadAll(true);
    const alsoQuick = loadAll(true);
    expect(passes.map((pass) => pass.quick)).toEqual([false, true]);
    passes[1]!.settle();
    await Promise.all([quick, alsoQuick]);
  });

  it("still waits its turn when a full load is asked for during a quick one", async () => {
    const quick = loadAll(true);
    const full = loadAll(false);
    const alsoFull = loadAll(false);
    expect(passes.map((pass) => pass.quick)).toEqual([true]);

    passes[0]!.settle();
    await quick;
    await drain();
    expect(passes.map((pass) => pass.quick)).toEqual([true, false]);
    passes[1]!.settle();
    await Promise.all([full, alsoFull]);
  });
});
