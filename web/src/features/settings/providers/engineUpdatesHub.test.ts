// @vitest-environment node
import { afterEach, expect, it, vi } from "vitest";
import type { HubSink } from "../../../api/streamHub";
import { followEngineUpdates, useEngineUpdates } from "./engineUpdates";

const followed: { topic: string; sink: HubSink; stop: () => void }[] = [];
vi.mock("../../../api/streamHub", () => ({
  followTopic: (topic: string, sink: HubSink) => {
    const stop = vi.fn();
    followed.push({ topic, sink, stop });
    return stop;
  },
}));

afterEach(() => {
  followed.length = 0;
  useEngineUpdates.setState({ running: {}, said: {}, logs: {}, ended: {} });
});

it("follows the engine-updates topic of the shared stream and shows each frame", () => {
  const stop = followEngineUpdates();
  expect(followed.map((entry) => entry.topic)).toEqual(["engine-updates"]);
  followed[0]?.sink.frames([{ kind: "started", engine: "codex", command: "npm i -g codex" }, { kind: "output", engine: "codex", line: "added 1 package" }]);
  expect(useEngineUpdates.getState().running).toEqual({ codex: "added 1 package" });
  stop();
  expect(followed[0]?.stop).toHaveBeenCalledTimes(1);
});

it("forgets what it showed after a gap, a resync or the end of the topic", () => {
  followEngineUpdates();
  const sink = followed[0]?.sink;
  for (const gap of [() => sink?.status("down"), () => sink?.resync?.(), () => sink?.closed("gone")]) {
    sink?.frames([{ kind: "started", engine: "codex", command: "npm i -g codex" }]);
    expect(useEngineUpdates.getState().running).toEqual({ codex: "npm i -g codex" });
    gap();
    expect(useEngineUpdates.getState().running).toEqual({});
  }
});
