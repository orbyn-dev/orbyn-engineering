import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetStreamHub, withoutSharedStream } from "./streamHub";
import type { EnvironmentTheme } from "../generated/EnvironmentTheme";
import { followEnvironmentTheme } from "./environmentEvents";
import { adoptEnvironmentTheme } from "../app/environmentTheme";
import { useUi } from "../product/state/ui";

const frame = (theme: EnvironmentTheme) => `data: ${JSON.stringify(theme)}\n\n`;

const streamOf = (text: string) =>
  new Response(
    new ReadableStream({
      start(controller) {
        controller.enqueue(new TextEncoder().encode(text));
        controller.close();
      },
    }),
    { status: 200 },
  );

describe("followEnvironmentTheme", () => {
  beforeEach(() => withoutSharedStream());
  afterEach(() => resetStreamHub());
  it("calls back with each readable theme and skips a malformed frame", async () => {
    const themes: EnvironmentTheme[] = [];
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        streamOf(
          frame({ name: "paper", set_at: 1 }) +
            "data: not json\n\n" +
            frame({ name: "dusk", set_at: 2 }),
        ),
      )
      .mockReturnValue(new Promise(() => undefined));
    vi.stubGlobal("fetch", fetchMock);

    const stop = followEnvironmentTheme((theme) => themes.push(theme));
    await vi.waitFor(() => expect(themes).toHaveLength(2));
    expect(themes).toEqual([
      { name: "paper", set_at: 1 },
      { name: "dusk", set_at: 2 },
    ]);
    stop();
  });

  it("reconnects after a delay and stops when aborted", async () => {
    vi.useFakeTimers();
    const fetchMock = vi.fn(async () => new Response(null, { status: 503 }));
    vi.stubGlobal("fetch", fetchMock);

    const stop = followEnvironmentTheme(() => undefined);
    await vi.advanceTimersByTimeAsync(0);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(3000);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    stop();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    vi.useRealTimers();
  });

  it("adopts a streamed theme once per newer publication, not an older or repeated one", async () => {
    useUi.getState().setPrefs({ theme: "dark", lightPreset: null, darkPreset: null, environmentThemeAppliedAt: 0 });
    const adopted: boolean[] = [];
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        streamOf(
          frame({ name: "light", set_at: 10 }) +
            frame({ name: "light", set_at: 10 }) +
            frame({ name: "dark", set_at: 5 }) +
            frame({ name: "dark", set_at: 11 }),
        ),
      )
      .mockReturnValue(new Promise(() => undefined));
    vi.stubGlobal("fetch", fetchMock);

    const stop = followEnvironmentTheme((theme) => adopted.push(adoptEnvironmentTheme(theme)));
    await vi.waitFor(() => expect(adopted).toHaveLength(4));
    expect(adopted).toEqual([true, false, false, true]);
    expect(useUi.getState().theme).toBe("dark");
    expect(useUi.getState().environmentThemeAppliedAt).toBe(11);
    stop();
  });
});
