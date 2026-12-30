import { registerHooks } from "node:module";

let raw = "";
for await (const chunk of process.stdin) {
  raw += chunk;
}
const { target, tsSource, schedule } = JSON.parse(raw);

const hooks = (() => {
  const s = [];
  let i = 0;
  let fx = [];
  let r = null;
  let cur = null;
  let q = false;
  const eq = (a, b) => a && b && a.length === b.length && a.every((v, k) => Object.is(v, b[k]));
  const run = () => {
    q = false;
    for (const [x, f] of fx.splice(0)) {
      x.c?.();
      x.c = f() || null;
    }
  };
  const draw = () => {
    i = 0;
    fx = [];
    cur = r();
    if (fx.length && !q) {
      q = true;
      queueMicrotask(run);
    }
    return cur;
  };
  const react = {
    useState(v) {
      const k = i++;
      if (!(k in s)) s[k] = typeof v === "function" ? v() : v;
      return [
        s[k],
        (n) => {
          const x = typeof n === "function" ? n(s[k]) : n;
          if (!Object.is(s[k], x)) {
            s[k] = x;
            draw();
          }
        },
      ];
    },
    useRef(v) {
      const k = i++;
      if (!(k in s)) s[k] = { current: v };
      return s[k];
    },
    useCallback(f, d) {
      const k = i++;
      if (!s[k] || !eq(s[k].d, d)) s[k] = { f, d };
      return s[k].f;
    },
    useEffect(f, d) {
      const k = i++;
      if (!s[k] || !d || !eq(s[k].d, d)) {
        s[k] = s[k] || { c: null };
        s[k].d = d;
        fx.push([s[k], f]);
      }
    },
  };
  return {
    react,
    mount(f) {
      r = f;
      return draw();
    },
    cur: () => cur,
    unmount() {
      for (const x of s) x?.c?.();
    },
  };
})();

let apiImpl = {};
const apiProxy = new Proxy(
  {},
  {
    get:
      (_, k) =>
      (...a) =>
        apiImpl[k](...a),
  },
);
let uiImpl = { openFileTab: () => undefined, pushToast: () => undefined };

const MOCK_URLS = new Map([
  ["react", "mock:///react"],
  ["../api", "mock:///api"],
  ["../../../lib/useAsync", "mock:///useAsync"],
  ["../../../api/bridge", "mock:///bridge"],
  ["../../../product/state/ui", "mock:///ui"],
  ["../files/openInEditor", "mock:///openInEditor"],
]);

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier === "target:///subject.ts") {
      return { url: specifier, shortCircuit: true };
    }
    const mockUrl = MOCK_URLS.get(specifier);
    if (mockUrl) {
      return { url: mockUrl, shortCircuit: true };
    }
    return nextResolve(specifier, context);
  },
  load(url, context, nextLoad) {
    if (url === "target:///subject.ts") {
      return { format: "module-typescript", source: tsSource, shortCircuit: true };
    }
    if (url === "mock:///react") {
      globalThis.__orbynReact = hooks.react;
      return {
        format: "module",
        source: "const r=globalThis.__orbynReact;export const {useCallback,useEffect,useRef,useState}=r;",
        shortCircuit: true,
      };
    }
    if (url === "mock:///api") {
      globalThis.__orbynApi = apiProxy;
      return { format: "module", source: "export const api=globalThis.__orbynApi;", shortCircuit: true };
    }
    if (url === "mock:///useAsync") {
      return { format: "module", source: "export const toFailure=e=>e;", shortCircuit: true };
    }
    if (url === "mock:///bridge") {
      return { format: "module", source: "export const bridge=()=>undefined;", shortCircuit: true };
    }
    if (url === "mock:///ui") {
      globalThis.__orbynUi = uiImpl;
      return {
        format: "module",
        source: "export const useUi={getState:()=>globalThis.__orbynUi};",
        shortCircuit: true,
      };
    }
    if (url === "mock:///openInEditor") {
      return {
        format: "module",
        source: "export const openInEditor=async()=>undefined;export const openThreadFileInCode=async()=>undefined;",
        shortCircuit: true,
      };
    }
    return nextLoad(url, context);
  },
});

const mod = await import("target:///subject.ts");
const flush = async () => {
  for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r));
};
const defer = () => {
  let resolve;
  const promise = new Promise((r) => {
    resolve = r;
  });
  return { promise, resolve };
};

const pending = { initial: [], current: [] };
const events = [];
let active = "initial";
let transferred = false;

if (target === "billing") {
  const conn = (org, t) => ({
    provider: "openai",
    status: "connected",
    org_id: org,
    label: t,
    base_url: "u",
    connected_at: t,
  });
  let mode = "ok";
  const q = [];
  apiImpl = {
    orgBilling: () =>
      q.length ? q.shift() : Promise.resolve({ connections: [conn("org-1", "initial")], providers: [] }),
    orgBillingReconcile: () =>
      mode === "ok"
        ? Promise.resolve({ provider: "openai", org_id: "org-1" })
        : mode === "revoke"
          ? Promise.reject({ code: "not_connected", message: "revoked" })
          : new Promise(() => {}),
  };
  hooks.mount(() => mod.useOrgBilling());
  await flush();
  for (const s of schedule.steps) {
    let app = null;
    let bad = false;
    if (s.kind === "startWork") {
      const d = defer();
      q.push(d.promise);
      d.done = hooks.cur().load();
      pending[s.owner].push(d);
    } else if (s.kind === "transferOwnership") {
      mode = "revoke";
      await hooks.cur().reconcile("openai");
      await flush();
      mode = "hang";
      active = s.owner;
      transferred = true;
    } else if (s.kind === "deliverCompletion") {
      const d = pending[s.owner].shift();
      if (d) {
        d.resolve({
          connections: [conn(s.owner === "initial" ? "org-1" : "org-2", s.owner)],
          providers: [],
        });
        await d.done;
        await flush();
        const st = hooks.cur().overview?.connections?.[0];
        if (transferred && s.owner === "initial") {
          if (st?.status === "connected") {
            app = "initial";
            bad = true;
            active = "initial";
          }
        } else if (transferred && s.owner === "current") {
          if (st?.status === "connected" && st?.org_id === "org-2") app = "current";
        } else if (st?.status === "connected") {
          app = "initial";
        }
      }
    }
    events.push([active, app, bad]);
  }
  hooks.unmount();
} else if (target === "permissions") {
  const timers = new Set();
  let tid = 1;
  globalThis.setInterval = () => {
    const id = tid++;
    timers.add(id);
    return id;
  };
  globalThis.clearInterval = (id) => {
    timers.delete(id);
  };
  mod.resetPermissionsBridge();
  const q = [];
  apiImpl = {
    computerPermissions: () =>
      q.length
        ? q.shift()
        : Promise.resolve({
            helper_installed: true,
            accessibility: false,
            screen_recording: false,
            microphone: false,
            platform: "macos",
          }),
  };
  for (const s of schedule.steps) {
    let app = null;
    let bad = false;
    if (s.kind === "startWork") {
      const d = defer();
      q.push(d.promise);
      d.done = mod.readPermissionsGuideStatus().then(
        (v) => ({ v }),
        (e) => ({ e }),
      );
      pending[s.owner].push(d);
    } else if (s.kind === "transferOwnership") {
      await mod.startPermissionsPoll();
      await flush();
      active = s.owner;
      transferred = true;
    } else if (s.kind === "deliverCompletion") {
      const d = pending[s.owner].shift();
      if (d) {
        const before = timers.size;
        const p =
          s.owner === "current"
            ? {
                helper_installed: true,
                accessibility: true,
                screen_recording: true,
                microphone: false,
                platform: "macos",
              }
            : {
                helper_installed: !transferred,
                accessibility: false,
                screen_recording: false,
                microphone: false,
                platform: "macos",
              };
        d.resolve(p);
        const res = await d.done;
        await flush();
        const after = timers.size;
        if (transferred && s.owner === "initial") {
          if (before > 0 && after === 0) {
            app = "initial";
            bad = true;
            active = "initial";
          }
        } else if (transferred && s.owner === "current") {
          if (res?.v?.helper_installed === true && res?.v?.accessibility === true && after > 0) {
            app = "current";
          }
        } else if (!res?.e) {
          app = "initial";
        }
      }
    }
    events.push([active, app, bad]);
  }
  mod.resetPermissionsBridge();
} else if (target === "diff_open_changed") {
  const openedTabs = [];
  const toasts = [];
  uiImpl.openFileTab = (tab) => openedTabs.push(tab);
  uiImpl.pushToast = (msg) => toasts.push(msg);
  const q = [];
  apiImpl = {
    resolveThreadPath: () => (q.length ? q.shift() : Promise.resolve({ checkout_path: "default.ts" })),
  };
  for (const s of schedule.steps) {
    let app = null;
    let bad = false;
    if (s.kind === "startWork") {
      const d = defer();
      q.push(d.promise);
      const ctrl = new AbortController();
      const path = s.owner === "initial" ? "initial.ts" : "current.ts";
      d.ctrl = ctrl;
      d.done = mod.openChanged("thread-1", "/repo", path, "tab", undefined, undefined, ctrl.signal);
      pending[s.owner].push(d);
    } else if (s.kind === "transferOwnership") {
      for (const entry of pending.initial) {
        entry.ctrl?.abort();
      }
      active = s.owner;
      transferred = true;
    } else if (s.kind === "deliverCompletion") {
      const d = pending[s.owner].shift();
      if (d) {
        const beforeLen = openedTabs.length;
        const path = s.owner === "initial" ? "initial.ts" : "current.ts";
        d.resolve({ checkout_path: path });
        await d.done;
        await flush();
        const added = openedTabs.slice(beforeLen);
        if (transferred && s.owner === "initial") {
          if (added.some((t) => t.path === "initial.ts")) {
            app = "initial";
            bad = true;
            active = "initial";
          }
        } else if (transferred && s.owner === "current") {
          if (added.some((t) => t.path === "current.ts") && toasts.length === 0) {
            app = "current";
          }
        } else if (added.some((t) => t.path === path)) {
          app = s.owner;
        }
      }
    }
    events.push([active, app, bad]);
  }
} else {
  throw new Error(`Unsupported Bug Immunity harness target: ${String(target)}`);
}

process.stdout.write(JSON.stringify({ terminal: "completed", reportedViolation: false, events }));
