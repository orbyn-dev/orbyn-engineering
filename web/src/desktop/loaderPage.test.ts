import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { JSDOM } from "jsdom";
import { describe, expect, it, vi } from "vitest";

const html = readFileSync(resolve(__dirname, "../../../desktop/loader/index.html"), "utf8");

type Invoke = (name: string, ...rest: unknown[]) => Promise<unknown>;

/** Loads the real loader page with its inline script running for the given query string. */
function load(
  query: string,
  invoke: Invoke = () => new Promise(() => {}),
  options: { urlBase?: string; drawnFrame?: boolean; includeInternals?: boolean; blurOnDisable?: boolean } = {},
) {
  const mock = vi.fn(invoke);
  const source = options.drawnFrame
    ? html.replace('<html lang="en">', '<html lang="en" data-frame="drawn">')
    : html;
  const dom = new JSDOM(source, {
    runScripts: "dangerously",
    url: `${options.urlBase ?? "http://loader.test/index.html"}${query}`,
    beforeParse(window) {
      if (options.includeInternals !== false) {
        (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = { invoke: mock };
      }
      if (options.blurOnDisable) {
        const desc = Object.getOwnPropertyDescriptor(window.HTMLButtonElement.prototype, "disabled");
        if (desc?.set && desc.get) {
          const getDisabled = desc.get;
          const setDisabled = desc.set;
          Object.defineProperty(window.HTMLButtonElement.prototype, "disabled", {
            configurable: true,
            enumerable: desc.enumerable,
            get(this: HTMLButtonElement) {
              return getDisabled.call(this);
            },
            set(this: HTMLButtonElement, value: boolean) {
              if (value && this.ownerDocument.activeElement === this) {
                this.blur();
              }
              setDisabled.call(this, value);
            },
          });
        }
      }
    },
  });
  const doc = dom.window.document;
  const el = (id: string) => doc.getElementById(id) as HTMLElement;
  const markShown = () => !el("mark").hasAttribute("hidden");
  const button = (id: string) => doc.getElementById(id) as HTMLButtonElement;
  return {
    doc,
    el,
    button,
    markShown,
    invoke: mock,
    flush: async () => {
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    },
  };
}

describe("loader page states", () => {
  it("starting: shows only the mark, with the title hidden for sighted users and read by the live region", () => {
    const { el, markShown } = load("");
    expect(el("title").textContent).toBe("Starting Orbyn…");
    expect(el("title").classList.contains("sr-only")).toBe(true);
    expect(el("live").getAttribute("role")).toBe("status");
    expect(el("live").textContent).toBe("Starting Orbyn…");
    expect(markShown()).toBe(true);
    expect(el("detail").hidden).toBe(true);
    expect(el("actions").hidden).toBe(true);
  });

  it("starting: an unknown state falls back to the starting page", () => {
    const { el } = load("?state=bogus");
    expect(el("live").textContent).toBe("Starting Orbyn…");
    expect(el("actions").hidden).toBe(true);
  });

  it("restarting: says the service restarts once on its own, with no buttons", () => {
    const { el, markShown } = load("?state=restarting");
    expect(el("title").textContent).toBe("Restarting the service…");
    expect(el("title").classList.contains("sr-only")).toBe(false);
    expect(el("detail").textContent).toBe("Orbyn restarts the service once on its own.");
    expect(el("detail").hidden).toBe(false);
    expect(el("live").textContent).toBe("Restarting the service… Orbyn restarts the service once on its own.");
    expect(markShown()).toBe(true);
    expect(el("actions").hidden).toBe(true);
  });

  it("failed: shows the failure text, hides the mark and offers the three buttons", () => {
    const { el, doc } = load("?state=failed");
    expect(el("title").textContent).toBe("Orbyn couldn’t start");
    expect(el("title").classList.contains("sr-only")).toBe(false);
    expect(el("detail").textContent).toBe("The service didn’t start.");
    expect(el("live").textContent).toBe("Orbyn couldn’t start The service didn’t start.");
    expect(el("actions").hidden).toBe(false);
    expect([...doc.querySelectorAll("#actions button")].map((b) => b.textContent)).toEqual(["Show log", "Try again", "Quit"]);
    expect(el("detail").nextElementSibling).toBe(el("actions"));
  });

  it("failed: shows the reason line as plain text, never as markup", () => {
    const { el } = load(`?state=failed&reason=${encodeURIComponent("port 5391 is in use")}`);
    const line = el("detail").nextElementSibling as HTMLElement;
    expect(line.tagName).toBe("P");
    expect(line.textContent).toBe("port 5391 is in use");

    const hostile = load(`?state=failed&reason=${encodeURIComponent("<b>x</b>")}`);
    const hostileLine = hostile.el("detail").nextElementSibling as HTMLElement;
    expect(hostileLine.textContent).toBe("<b>x</b>");
    expect(hostileLine.querySelector("b")).toBeNull();
    expect(hostile.doc.querySelector("main b")).toBeNull();
  });

  it("failed: adds no reason line when none is given", () => {
    const { el } = load("?state=failed");
    expect(el("detail").nextElementSibling).toBe(el("actions"));
  });

  it("repeated: says it stopped again, hides the mark and offers the three buttons", () => {
    const { el, doc } = load("?state=repeated");
    expect(el("title").textContent).toBe("Orbyn restarted once and stopped again");
    expect(el("detail").textContent).toBe("The service keeps stopping, so Orbyn can’t open.");
    expect(el("live").textContent).toBe("Orbyn restarted once and stopped again The service keeps stopping, so Orbyn can’t open.");
    expect(el("actions").hidden).toBe(false);
    expect([...doc.querySelectorAll("#actions button")].map((b) => b.textContent)).toEqual(["Show log", "Try again", "Quit"]);
  });

  it("repeated: ignores a reason line", () => {
    const { el } = load("?state=repeated&reason=nope");
    expect(el("detail").nextElementSibling).toBe(el("actions"));
  });

  // The script must set the hidden ATTRIBUTE: an <svg> has no `hidden` property (it belongs to HTMLElement), so
  // `mark.hidden = true` would leave the mark visible in failed and repeated.
  it.each([["failed"], ["repeated"]])("%s: hides the mark", (state) => {
    expect(load(`?state=${state}`).markShown()).toBe(false);
  });

  it("buttons are inert in the starting and restarting states", async () => {
    for (const query of ["", "?state=restarting"]) {
      const page = load(query);
      page.button("log").click();
      page.button("retry").click();
      page.button("quit").click();
      await page.flush();
      expect(page.invoke).not.toHaveBeenCalled();
    }
  });
});

describe.each([["failed"], ["repeated"]])("loader page commands in the %s state", (state) => {
  it.each([
    ["log", "show_core_log"],
    ["retry", "restart_core"],
    ["quit", "quit_core"],
  ])("%s button invokes %s with no argument", (id, name) => {
    const page = load(`?state=${state}`);
    page.button(id).click();
    expect(page.invoke).toHaveBeenCalledTimes(1);
    expect(page.invoke.mock.calls[0]).toEqual([name]);
  });

  it.each(["log", "retry", "quit"])("%s button is disabled while its call is pending and the others stay enabled", (id) => {
    const page = load(`?state=${state}`);
    page.button(id).click();
    expect(page.button(id).disabled).toBe(true);
    for (const other of ["log", "retry", "quit"].filter((o) => o !== id)) expect(page.button(other).disabled).toBe(false);
  });

  it.each([
    ["log", "show_core_log", "Couldn’t open the log. Try again."],
    ["retry", "restart_core", "Couldn’t restart the service. Try again."],
    ["quit", "quit_core", "Couldn’t quit Orbyn. Try again or close the window."],
  ])("%s button is enabled again and announces a safe alert after %s rejects", async (id, _name, expectedMessage) => {
    const query = state === "failed"
      ? `?state=failed&reason=${encodeURIComponent("port 5391 is in use")}`
      : `?state=${state}`;
    const rawError = new Error("ENOENT: /Users/private/secret.log\n    at reveal (file:///app/core.js:42:9)");
    const page = load(query, () => Promise.reject(rawError));
    const alert = page.el("command-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.getAttribute("aria-live")).toBe("assertive");
    expect(alert.hidden).toBe(true);

    page.button(id).click();
    expect(page.button(id).disabled).toBe(true);
    await page.flush();

    expect(page.button(id).disabled).toBe(false);
    expect(alert.hidden).toBe(false);
    expect(alert.textContent).toBe(expectedMessage);
    expect(alert.textContent).not.toContain("/Users/private");
    expect(alert.textContent).not.toContain("file:///");
    expect(alert.textContent).not.toContain("ENOENT");

    if (state === "failed") {
      expect(page.el("detail").textContent).toBe("The service didn’t start.");
      expect(page.el("detail").nextElementSibling?.textContent).toBe("port 5391 is in use");
    } else {
      expect(page.el("detail").textContent).toBe("The service keeps stopping, so Orbyn can’t open.");
    }
  });

  it("starting a new command attempt clears the previous command error", async () => {
    let calls = 0;
    const page = load(`?state=${state}`, () => {
      calls += 1;
      return calls === 1 ? Promise.reject(new Error("boom")) : new Promise(() => {});
    });
    const alert = page.el("command-error");

    page.button("retry").click();
    await page.flush();
    expect(alert.hidden).toBe(false);
    expect(alert.textContent).toBe("Couldn’t restart the service. Try again.");

    page.button("log").click();
    expect(alert.hidden).toBe(true);
    expect(alert.textContent).toBe("");
  });

  it("Show log clears a stale command error when it succeeds and stays repeatable", async () => {
    let calls = 0;
    const page = load(`?state=${state}`, () => {
      calls += 1;
      return calls === 1 ? Promise.reject(new Error("boom")) : Promise.resolve();
    });
    const alert = page.el("command-error");

    page.button("log").click();
    await page.flush();
    expect(page.button("log").disabled).toBe(false);
    expect(alert.hidden).toBe(false);
    expect(alert.textContent).toBe("Couldn’t open the log. Try again.");

    page.button("log").click();
    expect(alert.hidden).toBe(true);
    await page.flush();
    expect(page.button("log").disabled).toBe(false);
    expect(alert.hidden).toBe(true);
    expect(alert.textContent).toBe("");

    page.button("log").click();
    await page.flush();
    expect(page.button("log").disabled).toBe(false);
    expect(page.invoke).toHaveBeenCalledTimes(3);
  });

  it("Show log is enabled again after it resolves, while Try again and Quit stay disabled", async () => {
    const page = load(`?state=${state}`, () => Promise.resolve());
    page.button("log").click();
    page.button("retry").click();
    page.button("quit").click();
    expect(page.button("log").disabled).toBe(true);
    await page.flush();
    expect(page.button("log").disabled).toBe(false);
    expect(page.button("retry").disabled).toBe(true);
    expect(page.button("quit").disabled).toBe(true);
  });
});

function deferred() {
  let resolve!: () => void;
  let reject!: (err?: unknown) => void;
  const promise = new Promise<void>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function pendingCalls() {
  const calls: Array<ReturnType<typeof deferred>> = [];
  const invoke = () => {
    const next = deferred();
    calls.push(next);
    return next.promise;
  };
  const at = (index: number) => {
    const call = calls[index];
    if (!call) throw new Error(`Expected pending call at index ${index}`);
    return call;
  };
  return { invoke, at };
}

describe.each([["failed"], ["repeated"]])("loader page focus recovery in the %s state (UX-574)", (state) => {
  it.each(["log", "retry", "quit"])("%s restores focus after rejection and repeated rejection when it owned focus", async (id) => {
    const calls = pendingCalls();
    const page = load(`?state=${state}`, calls.invoke, { blurOnDisable: true });
    const btn = page.button(id);

    btn.focus();
    expect(page.doc.activeElement).toBe(btn);
    btn.click();
    expect(btn.disabled).toBe(true);
    expect(page.doc.activeElement).toBe(page.doc.body);

    calls.at(0).reject(new Error("boom 1"));
    await page.flush();
    expect(btn.disabled).toBe(false);
    expect(page.doc.activeElement).toBe(btn);

    btn.click();
    expect(btn.disabled).toBe(true);
    expect(page.doc.activeElement).toBe(page.doc.body);

    calls.at(1).reject(new Error("boom 2"));
    await page.flush();
    expect(btn.disabled).toBe(false);
    expect(page.doc.activeElement).toBe(btn);
  });

  it("Show log restores focus after resolving and stays repeatable", async () => {
    const calls = pendingCalls();
    const page = load(`?state=${state}`, calls.invoke, { blurOnDisable: true });
    const logBtn = page.button("log");

    logBtn.focus();
    logBtn.click();
    expect(logBtn.disabled).toBe(true);
    expect(page.doc.activeElement).toBe(page.doc.body);

    calls.at(0).resolve();
    await page.flush();
    expect(logBtn.disabled).toBe(false);
    expect(page.doc.activeElement).toBe(logBtn);

    logBtn.click();
    expect(page.doc.activeElement).toBe(page.doc.body);
    calls.at(1).resolve();
    await page.flush();
    expect(logBtn.disabled).toBe(false);
    expect(page.doc.activeElement).toBe(logBtn);
    expect(page.invoke).toHaveBeenCalledTimes(2);
  });

  it("does not steal focus if the user moved focus to another control while waiting", async () => {
    const call = deferred();
    const page = load(`?state=${state}`, () => call.promise, { drawnFrame: true, blurOnDisable: true });
    const retryBtn = page.button("retry");
    const quitBtn = page.button("quit");

    retryBtn.focus();
    retryBtn.click();
    expect(page.doc.activeElement).toBe(page.doc.body);

    quitBtn.focus();
    expect(page.doc.activeElement).toBe(quitBtn);

    call.reject(new Error("boom"));
    await page.flush();
    expect(retryBtn.disabled).toBe(false);
    expect(page.doc.activeElement).toBe(quitBtn);

    // Even if focus returned to body after visiting a window control, do not pull it back.
    const second = deferred();
    const page2 = load(`?state=${state}`, () => second.promise, { drawnFrame: true, blurOnDisable: true });
    const logBtn2 = page2.button("log");
    const minBtn2 = page2.button("win-minimize");
    logBtn2.focus();
    logBtn2.click();
    expect(page2.doc.activeElement).toBe(page2.doc.body);
    minBtn2.focus();
    minBtn2.blur();
    expect(page2.doc.activeElement).toBe(page2.doc.body);

    second.reject(new Error("boom"));
    await page2.flush();
    expect(logBtn2.disabled).toBe(false);
    expect(page2.doc.activeElement).toBe(page2.doc.body);
  });

  it("concurrent commands: latest owner wins regardless of settlement order", async () => {
    // Case 1: earlier attempt settles first, latest settles second.
    const firstCalls = pendingCalls();
    const page1 = load(`?state=${state}`, firstCalls.invoke, { blurOnDisable: true });
    const retry1 = page1.button("retry");
    const log1 = page1.button("log");

    retry1.focus();
    retry1.click();
    expect(page1.doc.activeElement).toBe(page1.doc.body);
    log1.focus();
    log1.click();
    expect(page1.doc.activeElement).toBe(page1.doc.body);

    firstCalls.at(0).reject(new Error("retry failed"));
    await page1.flush();
    expect(retry1.disabled).toBe(false);
    expect(page1.doc.activeElement).toBe(page1.doc.body);

    firstCalls.at(1).reject(new Error("log failed"));
    await page1.flush();
    expect(log1.disabled).toBe(false);
    expect(page1.doc.activeElement).toBe(log1);

    // Case 2: latest attempt settles first, earlier settles second.
    const secondCalls = pendingCalls();
    const page2 = load(`?state=${state}`, secondCalls.invoke, { blurOnDisable: true });
    const retry2 = page2.button("retry");
    const log2 = page2.button("log");

    retry2.focus();
    retry2.click();
    log2.focus();
    log2.click();

    secondCalls.at(1).reject(new Error("log failed"));
    await page2.flush();
    expect(page2.doc.activeElement).toBe(log2);

    secondCalls.at(0).reject(new Error("retry failed"));
    await page2.flush();
    expect(retry2.disabled).toBe(false);
    expect(page2.doc.activeElement).toBe(log2);

    // Case 3: second command clicked without gaining focus (macOS pointer behavior) still supersedes the first.
    const thirdCalls = pendingCalls();
    const page3 = load(`?state=${state}`, thirdCalls.invoke, { blurOnDisable: true });
    const retry3 = page3.button("retry");
    const log3 = page3.button("log");

    retry3.focus();
    retry3.click();
    expect(page3.doc.activeElement).toBe(page3.doc.body);
    log3.click();

    thirdCalls.at(0).reject(new Error("retry failed"));
    await page3.flush();
    expect(retry3.disabled).toBe(false);
    expect(page3.doc.activeElement).toBe(page3.doc.body);
  });

  it("does not force focus when activated without focus", async () => {
    const call = deferred();
    const page = load(`?state=${state}`, () => call.promise, { blurOnDisable: true });
    const retryBtn = page.button("retry");
    expect(page.doc.activeElement).toBe(page.doc.body);

    retryBtn.click();
    call.reject(new Error("boom"));
    await page.flush();
    expect(retryBtn.disabled).toBe(false);
    expect(page.doc.activeElement).toBe(page.doc.body);
  });
});

describe("loader page Windows borderless caption controls (NS-02)", () => {
  it.each([
    ["starting", ""],
    ["restarting", "?state=restarting"],
    ["failed", "?state=failed"],
    ["repeated", "?state=repeated"],
  ])("shows accessible Minimize and Close controls in %s state when data-frame=drawn", async (_name, query) => {
    const page = load(query, () => Promise.resolve(), {
      urlBase: "http://orbyn-startup.localhost/index.html",
      drawnFrame: true,
    });
    const controls = page.el("window-controls");
    expect(controls.hidden).toBe(false);
    expect(controls.getAttribute("role")).toBe("group");
    expect(controls.getAttribute("aria-label")).toBe("Window controls");

    const minimize = page.button("win-minimize");
    const close = page.button("win-close");
    expect(minimize.type).toBe("button");
    expect(minimize.getAttribute("aria-label")).toBe("Minimize");
    expect(close.type).toBe("button");
    expect(close.getAttribute("aria-label")).toBe("Close");

    minimize.click();
    close.click();
    await page.flush();
    expect(page.invoke.mock.calls).toEqual([["plugin:window|minimize"], ["plugin:window|close"]]);
  });

  it("keeps caption controls hidden and inert without data-frame=drawn, even on orbyn-startup.localhost", async () => {
    for (const urlBase of ["http://loader.test/index.html", "http://orbyn-startup.localhost/index.html"]) {
      for (const query of ["", "?state=restarting", "?state=failed", "?state=repeated"]) {
        const page = load(query, () => Promise.resolve(), { urlBase, drawnFrame: false });
        expect(page.el("window-controls").hidden).toBe(true);
        page.button("win-minimize").click();
        page.button("win-close").click();
        await page.flush();
        expect(page.invoke).not.toHaveBeenCalled();
      }
    }
  });

  it("ignores caption clicks safely when __TAURI_INTERNALS__ is absent", async () => {
    const page = load("", () => Promise.resolve(), { drawnFrame: true, includeInternals: false });
    expect(page.el("window-controls").hidden).toBe(false);
    expect(() => {
      page.button("win-minimize").click();
      page.button("win-close").click();
    }).not.toThrow();
    await page.flush();
  });
});
