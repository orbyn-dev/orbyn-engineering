import { useEffect, useRef, useState } from "react";
import { followTopic } from "../../api/streamHub";
import { forgetKept } from "../../lib/keptData";
import { useAsync } from "../../lib/useAsync";
import { loadDevMock } from "../../product/devMocks";
import { createCredentialsApi } from "./credentialsApi";
import { createHostControl } from "./hostControl";
import { hostCrashes, hostRows, rowsOfStatuses } from "./hostStatus";
import type { EngineHostApi, HostCrash, HostRow, KeyStorage } from "./contract";

/** The window stream topic of the host list: the `GET /api/engine-host` answer, pushed on each change. */
export const ENGINE_HOST_TOPIC = "engine-host";

/**
 * The real client for the engine host and API key storage. `hosts` and `crashes` read `GET /api/engine-host` (Local read) with the generated
 * types; a 404 is nothing reported. Stop and restart are Person routes (`hostControl.ts`); Try again is the restart. API key storage is real: `credentialsApi.ts` calls
 * `/api/settings/engine-credentials/{engine}` (not yet run against a real service).
 */
const credentials = createCredentialsApi();
const control = createHostControl();
const real: EngineHostApi = {
  writable: true,
  hosts: (signal) => hostRows(signal),
  followHosts: (onRows, onStatus) => followTopic(
    ENGINE_HOST_TOPIC,
    {
      frames: (events) => {
        for (const event of events) {
          const rows = rowsOfStatuses(event);
          if (rows !== null) onRows(rows);
        }
      },
      status: (status) => onStatus(status === "live"),
      closed: () => onStatus(false),
      resync: () => onStatus(false),
    },
    () => () => undefined,
  ),
  crashes: (signal) => hostCrashes(signal),
  retry: async (id, options) => {
    try {
      return await control.restart(id, options);
    } finally {
      forgetKept("engine-hosts:");
    }
  },
  stop: async (id, options) => {
    try {
      return await control.stop(id, options);
    } finally {
      forgetKept("engine-hosts:");
    }
  },
  storage: (signal) => credentials.storage(signal),
  decline: (id) => credentials.decline(id),
  saveKey: (id, key) => credentials.saveKey(id, key),
  removeOptIn: (id) => credentials.removeOptIn(id),
  removeKey: (id) => credentials.removeKey(id),
  retryKeychain: (id) => credentials.retryKeychain(id),
};

let current: EngineHostApi = real;
let version = 0;
const listeners = new Set<() => void>();

// Dev only: `#/preview/engine-host` installs the mock so the screens can be seen before the routes exist. In a
// production build the flag is false, this branch is dead code and the mock is never emitted.
if (__ORBYN_PREVIEWS__ && typeof location !== "undefined" && location.hash.startsWith("#/preview/engine-host")) {
  void loadDevMock<{ createEngineHostMock(options: { delayMs: number }): EngineHostApi }>("engineHost").then((module) => {
    if (module) setEngineHostApi(module.createEngineHostMock({ delayMs: 400 }));
  });
}

export const engineHostApi = (): EngineHostApi => current;

/** Tests and the dev-only preview install the mock here; `null` puts the real client back. */
export function setEngineHostApi(next: EngineHostApi | null): void {
  forgetKept("engine-hosts:");
  current = next ?? real;
  version += 1;
  for (const listener of listeners) listener();
}

function useApiVersion(): number {
  const [seen, setSeen] = useState(version);
  useEffect(() => {
    const listener = () => setSeen(version);
    listeners.add(listener);
    listener();
    return () => { listeners.delete(listener); };
  }, []);
  return seen;
}

const TRANSITIONAL = new Set(["starting", "crashed", "restarting"]);
const POLL_MS = 1500;

const sameHosts = (left: HostRow[] | null, right: HostRow[]): boolean =>
  left !== null && JSON.stringify(left) === JSON.stringify(right);

/**
 * The hosts the service reports, first read once and then followed on the window's shared `engine-host` topic. While the
 * topic is not live (an older service, a refused topic, a dropped stream, or a mock with no push), the read is polled every
 * 1.5 s while a host is starting or waiting to restart, only while the page is visible. `null` when none are reported.
 */
export function useEngineHosts(): { hosts: HostRow[] | null; reload(): void } {
  const seen = useApiVersion();
  const read = useAsync(`engine-hosts:${seen}`, (signal) => engineHostApi().hosts(signal), { keep: true, staleMs: 30_000 });
  const hosts = read.status === "ready" ? read.data : null;
  const moving = hosts?.some((row) => TRANSITIONAL.has(row.state)) ?? false;
  const { reload, refreshQuietly, setData } = read;
  const [live, setLive] = useState(false);
  const latest = useRef<HostRow[] | null>(hosts);
  latest.current = hosts;

  useEffect(() => {
    const follow = engineHostApi().followHosts;
    if (!follow) {
      setLive(false);
      return;
    }
    let stopped = false;
    const stop = follow(
      (rows) => {
        if (stopped || sameHosts(latest.current, rows)) return;
        latest.current = rows;
        setData(rows);
      },
      (isLive) => {
        if (!stopped) setLive(isLive);
      },
    );
    return () => {
      stopped = true;
      stop();
    };
  }, [seen, setData]);
  useEffect(() => {
    if (!moving || live) return;
    let timer: ReturnType<typeof setInterval> | null = null;
    let inFlight = false;
    let active = true;

    const poll = () => {
      if (!active || document.hidden || inFlight) return;
      inFlight = true;
      void Promise.resolve(refreshQuietly()).finally(() => {
        inFlight = false;
      });
    };

    const start = () => {
      if (timer !== null || document.hidden) return;
      timer = setInterval(poll, POLL_MS);
    };

    const stop = () => {
      if (timer === null) return;
      clearInterval(timer);
      timer = null;
    };

    const onVisibilityChange = () => {
      if (document.hidden) {
        stop();
      } else {
        poll();
        start();
      }
    };

    start();
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      active = false;
      stop();
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [moving, live, refreshQuietly]);
  return { hosts, reload };
}

/** True unless the service has no stop or restart route. */
export const hostWritable = (): boolean => engineHostApi().writable !== false;

export function useEngineHostCrashes(): HostCrash[] {
  const seen = useApiVersion();
  const read = useAsync(`engine-host-crashes:${seen}`, (signal) => engineHostApi().crashes(signal));
  return read.status === "ready" ? read.data : [];
}

export function useKeyStorage(): { rows: KeyStorage[] | null; reload(): void; replace(next: KeyStorage): void } {
  const seen = useApiVersion();
  const read = useAsync(`key-storage:${seen}`, (signal) => engineHostApi().storage(signal));
  const rows = read.status === "ready" ? read.data : null;
  // Every answer is applied to the rows as they are when it lands, not as they were at the click: two writes that settle before a
  // render each keep their own row, and a slower answer for one engine cannot put an older copy of another back.
  const latest = useRef<KeyStorage[] | null>(rows);
  latest.current = rows;
  const { setData } = read;
  const replace = (next: KeyStorage) => {
    const updated = (latest.current ?? []).map((row) => (row.engine_id === next.engine_id ? next : row));
    latest.current = updated;
    setData(updated);
  };
  return { rows, reload: read.reload, replace };
}
