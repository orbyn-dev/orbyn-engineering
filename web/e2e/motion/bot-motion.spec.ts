import { expect, test, type Page } from "@playwright/test";

type MotionWindow = Window & {
  __maxLoadReactions?: number;
  __layoutShifts?: number;
  __sawReaction?: boolean;
  __motion?: { names: Record<string, boolean>; props: Record<string, boolean>; maxRunning: number; samples: number; done?: boolean };
};

async function openPreview(page: Page, reducedMotion: "no-preference" | "reduce" = "no-preference") {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.emulateMedia({ reducedMotion });
  await page.addInitScript(() => {
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ welcomeDone: true, foldersNotice: false, projectFolders: true }));
  });
  await page.goto("/#/preview/crew/bot-faces");
  await expect(page.locator("[data-bot-load-face]")).toHaveCount(20);
}

async function clickReplay(page: Page) {
  await page.evaluate(() => {
    const button = Array.from(document.querySelectorAll("button")).find((node) => node.textContent?.trim() === "Replay reactions");
    (button as HTMLButtonElement | undefined)?.click();
  });
}

async function layoutSnapshot(page: Page) {
  return page.evaluate(() => ({
    slots: Array.from(document.querySelectorAll("[data-bot-load-face]"), (node) => {
      const rect = node.getBoundingClientRect();
      return [Math.round(rect.x), Math.round(rect.y), Math.round(rect.width), Math.round(rect.height)];
    }),
    page: {
      scrollX: window.scrollX,
      scrollY: window.scrollY,
      scrollWidth: document.documentElement.scrollWidth,
      scrollHeight: document.documentElement.scrollHeight,
    },
  }));
}

test("idle eyes glance independently of blinking and rest between looks", async ({ page }) => {
  await openPreview(page);
  const groups = page.locator('.bfp-hero-row [data-state="idle"] .bb-eyes > .bb-eyes-open');
  const eyes = groups.first();
  await eyes.scrollIntoViewIfNeeded();
  await expect(eyes).toHaveCSS("animation-play-state", "running");
  await expect(eyes.locator(".bb-eye").first()).toHaveCSS("animation-name", "bb-eye-blink");
  const delays = await groups.evaluateAll((nodes) => nodes.map((node) => getComputedStyle(node).animationDelay));
  expect(new Set(delays).size).toBeGreaterThan(1);

  const positions = await eyes.evaluate((node) => {
    const gaze = node.getAnimations().find((a) => a instanceof CSSAnimation && a.animationName === "bb-idle-gaze");
    if (!gaze?.effect) throw new Error("No idle gaze on the open eyes");
    const { delay = 0, duration } = gaze.effect.getComputedTiming();
    gaze.pause();
    // Seek through one full cycle, accounting for each bot's seeded start offset.
    return Array.from({ length: 21 }, (_, step) => {
      gaze.currentTime = delay + Number(duration) * (1 + step / 20);
      return new DOMMatrixReadOnly(getComputedStyle(node).transform).e;
    });
  });
  expect(Math.max(...positions)).toBeGreaterThan(0);
  expect(Math.min(...positions)).toBeLessThan(0);
  expect(positions.filter((x) => Math.abs(x) < 0.01).length).toBeGreaterThan(10);
  expect(positions.at(-1)).toBeCloseTo(0);

  await page.getByRole("radio", { name: "Off", exact: true }).check();
  await expect(eyes).toHaveCSS("animation-name", "none");
  await expect(eyes.locator(".bb-eye").first()).toHaveCSS("animation-name", "none");
});

test("20 simultaneous faces react once with transform and opacity only and zero layout shift", async ({ page }) => {
  await openPreview(page);
  const load = page.locator(".bfp-load");
  await load.scrollIntoViewIfNeeded();
  await page.waitForFunction(() => {
    const faces = Array.from(document.querySelectorAll("[data-bot-load-face] .bf-root"));
    return faces.length === 20 && faces.every((face) => !face.hasAttribute("data-offscreen"));
  });
  const before = await layoutSnapshot(page);

  await page.evaluate(() => {
    const host = window as unknown as MotionWindow;
    host.__layoutShifts = 0;
    const observer = new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        const shift = entry as PerformanceEntry & { value?: number; hadRecentInput?: boolean };
        if (!shift.hadRecentInput) host.__layoutShifts = (host.__layoutShifts ?? 0) + (shift.value ?? 0);
      }
    });
    observer.observe({ type: "layout-shift", buffered: false });
    const row = document.querySelector(".bfp-load")!;
    host.__motion = { names: {}, props: {}, maxRunning: 0, samples: 0, done: false };
    host.__maxLoadReactions = 0;
    const update = () => {
      const count = document.querySelectorAll("[data-bot-load-face] [data-reaction]").length;
      host.__maxLoadReactions = Math.max(host.__maxLoadReactions ?? 0, count);
    };
    new MutationObserver(update).observe(row, { subtree: true, attributes: true, attributeFilter: ["data-reaction"] });
    update();
    const started = performance.now();
    const tick = () => {
      const running = row.getAnimations({ subtree: true }).filter((animation) => animation.playState === "running");
      const motion = host.__motion!;
      motion.maxRunning = Math.max(motion.maxRunning, running.length);
      motion.samples += 1;
      for (const animation of running) {
        const css = animation as CSSAnimation;
        if (css.animationName) motion.names[css.animationName] = true;
        const effect = animation.effect as KeyframeEffect | null;
        for (const frame of effect?.getKeyframes?.() ?? []) {
          for (const key of Object.keys(frame)) {
            if (!["offset", "computedOffset", "easing", "composite"].includes(key)) motion.props[key] = true;
          }
        }
      }
      if (performance.now() - started < 700) requestAnimationFrame(tick);
      else motion.done = true;
    };
    requestAnimationFrame(tick);
  });

  await clickReplay(page);
  await page.waitForFunction(() => (window as unknown as MotionWindow).__motion?.done === true);
  await page.waitForFunction(() => document.querySelectorAll("[data-bot-load-face] [data-reaction]").length === 0);
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  const after = await layoutSnapshot(page);
  expect(after).toEqual(before);
  const measured = await page.evaluate(() => {
    const host = window as unknown as MotionWindow;
    return { reactions: host.__maxLoadReactions, shifts: host.__layoutShifts, motion: host.__motion };
  });
  expect(measured.reactions).toBe(20);
  expect(measured.shifts).toBe(0);
  expect(measured.motion?.samples).toBeGreaterThan(10);
  expect(measured.motion?.maxRunning).toBeGreaterThanOrEqual(20);
  expect(Object.keys(measured.motion?.props ?? {}).sort()).toEqual(["opacity", "transform"]);
  for (const name of ["bf-rx-assigned", "bf-rx-reading", "bf-rx-building", "bf-rx-waiting", "bb-celebrate", "bf-rx-verified-eyes", "bf-rx-failure"]) {
    expect(measured.motion?.names[name], name).toBe(true);
  }
  await expect(page.locator(".bfp-mini [data-reaction], .bfp-mini [data-reaction-static]")).toHaveCount(0);
});

test("offscreen faces do no animation work and never replay the gesture when scrolled into view", async ({ page }) => {
  await openPreview(page);
  // The style picker can fill the initial viewport. Keep a real replay target visible.
  const example = page.locator('.bfp-react [data-variant="subtle"] .bf-root').first();
  await example.scrollIntoViewIfNeeded();
  await expect(example).toBeInViewport();
  await expect(example).not.toHaveAttribute("data-offscreen");
  await expect(page.locator("[data-bot-load-face] .bf-root[data-offscreen]")).toHaveCount(20);
  const loadTop = await page.locator('.bfp-load').evaluate((node) => node.getBoundingClientRect().top);
  expect(loadTop).toBeGreaterThan(800);
  await page.evaluate(() => {
    const host = window as unknown as MotionWindow;
    host.__maxLoadReactions = 0;
    host.__sawReaction = false;
    const row = document.querySelector(".bfp-load")!;
    const update = () => {
      const count = document.querySelectorAll("[data-bot-load-face] [data-reaction]").length;
      host.__maxLoadReactions = Math.max(host.__maxLoadReactions ?? 0, count);
    };
    new MutationObserver(update).observe(row, { subtree: true, attributes: true, attributeFilter: ["data-reaction"] });
    new MutationObserver(() => {
      if (document.querySelector("[data-reaction]")) host.__sawReaction = true;
    }).observe(document, { subtree: true, attributes: true, attributeFilter: ["data-reaction"] });
  });
  await clickReplay(page);
  // Wait for the visible replay reactions to start and finish; the offscreen row must have stayed out.
  await page.waitForFunction(() => {
    const host = window as unknown as MotionWindow;
    return host.__sawReaction === true && document.querySelectorAll("[data-reaction]").length === 0;
  });
  const offscreen = await page.evaluate(() => {
    const row = document.querySelector(".bfp-load")!;
    const host = window as unknown as MotionWindow;
    return {
      running: row.getAnimations({ subtree: true }).filter((animation) => animation.playState === "running").length,
      reactions: document.querySelectorAll("[data-bot-load-face] [data-reaction]").length,
      static: document.querySelectorAll("[data-bot-load-face] [data-reaction-static]").length,
      max: host.__maxLoadReactions,
    };
  });
  expect(offscreen.running).toBe(0);
  expect(offscreen.reactions).toBe(0);
  expect(offscreen.static).toBe(0);
  expect(offscreen.max).toBe(0);

  await page.locator(".bfp-load").scrollIntoViewIfNeeded();
  await page.waitForFunction(() => {
    const faces = Array.from(document.querySelectorAll("[data-bot-load-face] .bf-root"));
    return faces.length === 20 && faces.every((face) => !face.hasAttribute("data-offscreen"));
  });
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  await expect(page.locator("[data-bot-load-face] [data-reaction]")).toHaveCount(0);
  await expect(page.locator("[data-bot-load-face] [data-reaction-static]")).toHaveCount(0);
});

test("handoff glances right in a horizontal lane and down in the vertical thread strip", async ({ page }) => {
  await openPreview(page);
  const card = page.locator(".bfp-react").filter({ has: page.locator(".bfp-slot-strip") });
  await card.scrollIntoViewIfNeeded();
  await page.waitForFunction(() => {
    const faces = Array.from(document.querySelectorAll(".bfp-slot-pair .bf-root, .bfp-slot-strip .bf-root"));
    return faces.length === 8 && faces.every((face) => !face.hasAttribute("data-offscreen"));
  });
  await clickReplay(page);
  await page.waitForFunction(() => {
    const lane = '.bfp-slot-pair .bf-root[data-reaction="handoff"][data-reaction-side="sender"][data-reaction-direction="right"]';
    const strip = '.bfp-slot-strip .bf-root[data-reaction="handoff"][data-reaction-side="sender"][data-reaction-direction="down"]';
    const laneFaces = document.querySelectorAll(lane);
    const stripFaces = document.querySelectorAll(strip);
    if (laneFaces.length !== 2 || stripFaces.length !== 1) return false;
    const laneHead = getComputedStyle(laneFaces[0]!.querySelector(".bf-head")!).animationName;
    const laneEyes = getComputedStyle(laneFaces[0]!.querySelector(".bf-eyes")!).animationName;
    const stripHead = getComputedStyle(stripFaces[0]!.querySelector(".bf-head")!).animationName;
    const stripEyes = getComputedStyle(stripFaces[0]!.querySelector(".bf-eyes")!).animationName;
    const laneRecipients = document.querySelectorAll('.bfp-slot-pair .bf-root[data-reaction="handoff"][data-reaction-side="recipient"][data-reaction-direction="right"]').length;
    const stripRecipients = document.querySelectorAll('.bfp-slot-strip .bf-root[data-reaction="handoff"][data-reaction-side="recipient"][data-reaction-direction="down"]').length;
    return laneHead === "bf-rx-handoff-send" && laneEyes === "bf-rx-handoff-send-eyes"
      && stripHead === "bf-rx-handoff-send-down" && stripEyes === "bf-rx-handoff-send-down-eyes"
      && laneRecipients === 2 && stripRecipients === 1;
  }, null, { timeout: 2000 });
});

test("reduced motion keeps every face still and uses the static alternatives", async ({ page }) => {
  await openPreview(page, "reduce");
  await page.locator(".bfp-load").scrollIntoViewIfNeeded();
  await page.waitForFunction(() => {
    const faces = Array.from(document.querySelectorAll("[data-bot-load-face] .bf-root"));
    return faces.length === 20 && faces.every((face) => !face.hasAttribute("data-offscreen"));
  });
  await clickReplay(page);
  await page.waitForFunction(() =>
    document.querySelectorAll("[data-bot-load-face] [data-reaction-static]").length === 20);
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  const reduced = await page.evaluate(() => ({
    stageRunning: document.querySelector(".bfp-stage")!.getAnimations({ subtree: true })
      .filter((animation) => animation.playState === "running").length,
    reactions: document.querySelectorAll("[data-reaction]").length,
    staticLoad: document.querySelectorAll("[data-bot-load-face] [data-reaction-static]").length,
    staticAssigned: document.querySelectorAll('[data-reaction-static="assigned"]').length,
    staticVerified: document.querySelectorAll('[data-reaction-static="verified"]').length,
  }));
  expect(reduced.stageRunning).toBe(0);
  expect(reduced.reactions).toBe(0);
  expect(reduced.staticLoad).toBe(20);
  expect(reduced.staticAssigned).toBeGreaterThan(0);
  expect(reduced.staticVerified).toBeGreaterThan(0);
  for (const size of [16, 24]) {
    await expect(page.locator(`.bfp-mini [data-size="${size}"][data-animated="false"][data-reaction-static="assigned"]`)).toHaveCount(4);
  }
  const verified = page.locator('[data-bot-load-face] [data-reaction-static="verified"]').first();
  await expect(verified.locator(".bb-eyes-happy")).toHaveCSS("opacity", "1");
  await expect(verified.locator(".bb-eyes-open")).toHaveCSS("opacity", "0");
  await expect(page.locator(".bfp-stage [data-reaction]")).toHaveCount(0);
});
