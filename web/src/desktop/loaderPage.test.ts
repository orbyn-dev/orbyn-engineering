import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { JSDOM } from "jsdom";
import { describe, expect, it, vi } from "vitest";

const html = readFileSync(resolve(__dirname, "../../../desktop/loader/index.html"), "utf8");

type Invoke = (name: string, ...rest: unknown[]) => Promise<unknown>;

/** Loads the real loader page with its inline script running for the given query string. */
function load(query: string, invoke: Invoke = () => new Promise(() => {})) {
  const mock = vi.fn(invoke);
  const dom = new JSDOM(html, {
    runScripts: "dangerously",
    url: `http://loader.test/index.html${query}`,
    beforeParse(window) {
      (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = { invoke: mock };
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
    ["log", "show_core_log"],
    ["retry", "restart_core"],
    ["quit", "quit_core"],
  ])("%s button is enabled again after the call is rejected", async (id) => {
    const page = load(`?state=${state}`, () => Promise.reject(new Error("no")));
    page.button(id).click();
    expect(page.button(id).disabled).toBe(true);
    await page.flush();
    expect(page.button(id).disabled).toBe(false);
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

describe("startup frames", () => {
  const buttonLabels = (doc: Document) => [...doc.querySelectorAll("#actions button")].map((b) => b.textContent);

  it("startup-starting: draws only the mark; the title is hidden for sighted users and read by the live region", () => {
    const { el, markShown, doc } = load("");
    expect(markShown()).toBe(true);
    expect(el("title").textContent).toBe("Starting Orbyn…");
    expect(el("title").classList.contains("sr-only")).toBe(true);
    expect(el("live").getAttribute("role")).toBe("status");
    expect(el("live").textContent).toBe("Starting Orbyn…");
    expect(el("detail").hidden).toBe(true);
    expect(el("actions").hidden).toBe(true);
    expect(doc.querySelectorAll("#actions button")).toHaveLength(3);
  });

  it("startup-restarting: shows the mark with the two lines and no buttons", () => {
    const { el, markShown } = load("?state=restarting");
    expect(markShown()).toBe(true);
    expect(el("title").textContent).toBe("Restarting the service…");
    expect(el("title").classList.contains("sr-only")).toBe(false);
    expect(el("detail").textContent).toBe("Orbyn restarts the service once on its own.");
    expect(el("detail").hidden).toBe(false);
    expect(el("actions").hidden).toBe(true);
  });

  it("startup-failed: says the service stopped again, hides the mark and offers Show log, Try again and Quit", () => {
    const { el, doc, markShown } = load("?state=repeated");
    expect(markShown()).toBe(false);
    expect(el("title").textContent).toBe("Orbyn restarted once and stopped again");
    expect(el("detail").textContent).toBe("The service keeps stopping, so Orbyn can’t open.");
    expect(el("actions").hidden).toBe(false);
    expect(buttonLabels(doc)).toEqual(["Show log", "Try again", "Quit"]);
  });

  it("startup-failed-other: says the service didn't start, with the reported reason on one muted line", () => {
    const { el, doc, markShown } = load(`?state=failed&reason=${encodeURIComponent("Port 5173 is already in use.")}`);
    expect(markShown()).toBe(false);
    expect(el("title").textContent).toBe("Orbyn couldn’t start");
    expect(el("detail").textContent).toBe("The service didn’t start.");
    const reason = el("detail").nextElementSibling as HTMLElement;
    expect(reason.textContent).toBe("Port 5173 is already in use.");
    expect(el("actions").hidden).toBe(false);
    expect(buttonLabels(doc)).toEqual(["Show log", "Try again", "Quit"]);
  });
});
