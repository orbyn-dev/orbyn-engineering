import { readFileSync } from "node:fs";
import type { ClientRequest } from "node:http";
import { availableParallelism } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import type { Plugin } from "vite";
import { defineConfig } from "vitest/config";
import { mockApi } from "./mock/plugin.ts";

const webRoot = dirname(fileURLToPath(import.meta.url));
const normalizePath = (id: string) => (id.split(/[?#]/)[0] ?? id).replace(/\\/g, "/");
const LUCIDE_RUNTIME_MODULES = /node_modules[\\/]lucide-react[\\/]dist[\\/]esm[\\/](?:lucide-react|createLucideIcon|Icon|context)\.mjs$|node_modules[\\/]lucide-react[\\/]dist[\\/]esm[\\/]shared[\\/]/;
const staticLucideIcons = new Set<string>();

/**
 * `npm run dev` serves the deterministic mock API. Set ORBYN_API to a running
 * orbynd origin to proxy to the real service instead. The mock is a dev-server
 * plugin outside `src`, so no application module can import it into a build;
 * scripts/assert-no-mock.mjs checks the output of every production build.
 */
const realApi = process.env.ORBYN_API;

/**
 * Production chunk split, so a deploy re-downloads only what changed instead of a single app script:
 * the vendor chunks change with a dependency upgrade, `app-core` holds the shared layers, and the UI
 * is split along feature boundaries. Chunk names follow web/src/features.
 *
 * Vite 8's rolldown bundler deprecates rollupOptions/manualChunks in favour of output.codeSplitting.
 * Groups are ordered the way features depend on each other: a group's imports already sit in a group
 * above it, and a chunk does not pull its dependencies in (includeDependenciesRecursively is off), so
 * every chunk imports only chunks ordered before it. That keeps the chunk graph acyclic, and each
 * chunk's top-level code executes after what it imports.
 */
const chunkGroups = [
  // Vite injects a preload helper into the chunk that hosts it; give it its own chunk so no other
  // chunk has to import the entry chunk back to reach it.
  { name: "vendor-runtime", test: /preload-helper/ },
  { name: "vendor-react", test: /node_modules[\\/](?:react|react-dom|scheduler)[\\/]/ },
  // `$initial` keeps lucide's full icon catalog out of initial boot: only icons statically
  // imported by boot modules join this chunk.
  { name: "vendor-icons", test: /node_modules[\\/]lucide-react[\\/]/, tags: ["$initial" as const] },
  // The shared layers, and the only other static dependency shared between them (zustand).
  // `$initial` keeps lazy product modules (such as extended provider brand marks) out of boot.
  {
    name: "app-core",
    test: (id: string) =>
      /[\\/]src[\\/](?:api|generated|lib|product|styles|ui)[\\/]/.test(id) || /node_modules[\\/]zustand[\\/]/.test(id),
    tags: ["$initial" as const],
  },
  // Shell-resident feature modules statically reachable from the entry (sidebar, nav badges,
  // notifications, floating chrome): isolated from lazy route feature chunks below so React.lazy
  // screens (Settings, Crew, Pages, Panels, Thread) are never eagerly preloaded on initial boot.
  { name: "app-shell", test: /[\\/]src[\\/]features[\\/]/, tags: ["$initial" as const] },
  // Features the rest build on: none of these imports another feature.
  { name: "app-foundation", test: /[\\/]src[\\/]features[\\/](?:account|codemode|content|cursorthread|devices|enginehost|library|platform|profiles|snapshot|usage)[\\/]/ },
  { name: "app-crew", test: /[\\/]src[\\/]features[\\/]crew[\\/]/ },
  // Source-control and workspace pages, built on the chunks above.
  { name: "app-pages", test: /[\\/]src[\\/]features[\\/](?:family|issues|plugins|pulls|repos|skills|tools|workspace)[\\/]/ },
  { name: "app-panels", test: /[\\/]src[\\/]features[\\/]panels[\\/]/ },
  { name: "app-thread", test: /[\\/]src[\\/]features[\\/]thread[\\/]/ },
  // Settings reaches every feature; onboarding reaches thread and workspace. They stay apart so the
  // home screen, which is an onboarding screen, does not fetch Settings with it.
  { name: "app-onboarding", test: /[\\/]src[\\/]features[\\/]onboarding[\\/]/ },
  { name: "app-settings", test: /[\\/]src[\\/]features[\\/]settings[\\/]/ },
  // Core CodeMirror runtime (excluding lazy @codemirror/lang-* grammars and legacy-modes):
  // keeps codemirror's top-level basicSetup acyclic from app-features / IdeWorkspace / CodeEditor
  // when booting directly into Code mode on page reload.
  {
    name: "vendor-codemirror",
    test: /node_modules[\\/](?:codemirror[\\/]|@codemirror[\\/](?:autocomplete|commands|language|lint|search|state|view)[\\/]|@lezer[\\/](?:common|highlight|lr)[\\/])/,
  },
  // A feature not named above waits for every group it might import; a feature that others import
  // instead belongs in the group before its dependents.
  { name: "app-features", test: /[\\/]src[\\/]features[\\/]/ },
  // Statically imported non-initial Lucide icons stay separate from the full dynamic catalog so
  // lazy routes only fetch the icons they actually import.
  {
    name: "vendor-icons-routes",
    test: (id: string) => staticLucideIcons.has(normalizePath(id)) || LUCIDE_RUNTIME_MODULES.test(id),
  },
  // Dynamic-only Lucide icons loaded lazily for custom project overrides and the icon picker.
  { name: "vendor-icons-catalog", test: /node_modules[\\/]lucide-react[\\/]/ },
];

/** The service accepts only its own Origin, and the browser's here is the dev port. */
const dropOrigin = (proxy: { on(event: "proxyReq", listener: (request: ClientRequest) => void): unknown }) =>
  proxy.on("proxyReq", (request) => request.removeHeader("origin"));

/**
 * The service serves this build with `font-src 'self'` (crates/orbynd/src/routes/ui.rs), so a font
 * inlined as a `data:` URI is blocked and the text falls back to a system font. Vite's default
 * inlines assets under 4 KiB, which caught the small KaTeX and JetBrains Mono subsets, so every
 * font stays a file under /assets/ and every other asset keeps the default rule.
 * scripts/assert-no-inlined-fonts.mjs checks the output of every production build.
 */
const fontAsset = /\.(?:woff2?|ttf|otf|eot)$/i;

/** Tracks Lucide icon modules statically imported by app code so lazy routes never pull the full dynamic catalog. */
function trackStaticLucideIcons(): Plugin {
  const esmDir = resolve(webRoot, "node_modules/lucide-react/dist/esm");
  const exportToIconPath = new Map<string, string>();
  const STATIC_NAMED_IMPORT = /\b(?:import|export)\s*\{([^}]*)\}\s*from\s*["']lucide-react(?:\/icons)?["']/g;
  const DIRECT_ICON_IMPORT = /\b(?:import|export)[^;]*?\sfrom\s*["']lucide-react\/icons\/([^"']+)["']/g;

  return {
    name: "orbyn-track-static-lucide-icons",
    buildStart() {
      staticLucideIcons.clear();
      exportToIconPath.clear();
      const entry = readFileSync(resolve(esmDir, "lucide-react.mjs"), "utf8");
      for (const match of entry.matchAll(/^export\s*\{([^}]+)\}\s*from\s*'(\.\/icons\/[^']+)';$/gm)) {
        const [, specifiers, relTarget] = match;
        if (!specifiers || !relTarget) continue;
        const targetPath = normalizePath(resolve(esmDir, relTarget));
        for (const item of specifiers.split(",")) {
          const parts = item.trim().split(/\s+as\s+/);
          const exportedName = (parts[1] ?? parts[0] ?? "").trim();
          if (exportedName) exportToIconPath.set(exportedName, targetPath);
        }
      }
    },
    moduleParsed(info) {
      const id = normalizePath(info.id);
      if (id.startsWith("\0") || id.includes("/node_modules/lucide-react/") || !info.code) return;
      if (!info.code.includes("lucide-react")) return;
      for (const match of info.code.matchAll(STATIC_NAMED_IMPORT)) {
        const block = match[1];
        if (!block) continue;
        for (const raw of block.split(",")) {
          const cleaned = raw.trim().replace(/^type\s+/, "");
          const importedName = cleaned.split(/\s+as\s+/)[0]?.trim();
          if (!importedName) continue;
          const resolved = exportToIconPath.get(importedName);
          if (resolved) staticLucideIcons.add(resolved);
        }
      }
      for (const match of info.code.matchAll(DIRECT_ICON_IMPORT)) {
        const iconSlug = match[1]?.replace(/\.mjs$/, "");
        if (iconSlug) staticLucideIcons.add(normalizePath(resolve(esmDir, `icons/${iconSlug}.mjs`)));
      }
    },
  };
}

/** Strips legacy .woff and .ttf fallbacks inside @font-face blocks that already declare .woff2. */
function woff2OnlyVendorFonts(): Plugin {
  return {
    name: "orbyn-woff2-only-vendor-fonts",
    enforce: "pre",
    transform(code, id) {
      const cleanId = id.split(/[?#]/)[0] ?? id;
      if (!/node_modules[\\/].*\.css$/i.test(cleanId) || !code.includes(".woff2")) return null;
      const next = code.replace(/@font-face\s*\{[^}]*\}/gi, (block) => {
        if (!/\.woff2\b/i.test(block)) return block;
        return block
          .replace(/,\s*url\([^)]+\.woff\)\s*format\(["']woff["']\)/gi, "")
          .replace(/url\([^)]+\.woff\)\s*format\(["']woff["']\)\s*,/gi, "")
          .replace(/,\s*url\([^)]+\.ttf\)\s*format\(["']truetype["']\)/gi, "")
          .replace(/url\([^)]+\.ttf\)\s*format\(["']truetype["']\)\s*,/gi, "");
      });
      return next === code ? null : { code: next, map: null };
    },
  };
}

/** Preloads the hashed Latin Geist Variable .woff2 font in production index.html under CSP font-src 'self'. */
function preloadGeistLatin(): Plugin {
  let resolvedBase = "/";
  return {
    name: "orbyn-preload-geist-latin",
    configResolved(config) {
      resolvedBase = config.base.endsWith("/") ? config.base : `${config.base}/`;
    },
    transformIndexHtml: {
      order: "post",
      handler(_html, ctx) {
        if (!ctx.bundle) return [];
        const geistLatin = Object.values(ctx.bundle).find(
          (item) => item.type === "asset" && /^assets\/geist-latin-wght-normal-[^/]+\.woff2$/.test(item.fileName),
        );
        if (!geistLatin) return [];
        const href = `${resolvedBase}${geistLatin.fileName.replace(/^\/+/, "")}`;
        return [
          {
            tag: "link",
            attrs: {
              rel: "preload",
              as: "font",
              type: "font/woff2",
              href,
              crossorigin: "",
            },
            injectTo: "head",
          },
        ];
      },
    },
  };
}

export default defineConfig(({ command, mode }) => ({
  worker: { format: "es" },
  // The platform design screens (src/features/platform) exist only outside production builds.
  define: { __ORBYN_PREVIEWS__: JSON.stringify(mode !== "production") },
  // Mermaid ships a nested katex copy; dedupe so Tex.tsx and mermaid share a single katex chunk.
  resolve: { dedupe: ["katex"] },
  plugins: [react(), trackStaticLucideIcons(), woff2OnlyVendorFonts(), preloadGeistLatin(), ...(command === "serve" && !realApi ? [mockApi()] : [])],
  server: {
    port: 5273,
    strictPort: false,
    proxy: realApi
      ? {
          "/api": { target: realApi, configure: dropOrigin },
          "/auth": { target: realApi, configure: dropOrigin },
          "/ws": { target: realApi, ws: true },
        }
      : undefined,
  },
  build: {
    target: "es2022",
    sourcemap: false,
    // A chunk that outgrows the default 500 kB warning is a split to revisit, not to hide.
    rolldownOptions: {
      output: { codeSplitting: { includeDependenciesRecursively: false, groups: chunkGroups } },
    },
    assetsInlineLimit: (filePath) => (fontAsset.test(filePath) ? false : undefined),
  },
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["./src/test-setup.ts"],
    include: ["src/**/*.test.{ts,tsx}", "mock/**/*.test.ts", "scripts/**/*.test.mjs", "tools/**/*.test.ts", "e2e/counterexamples/runner/**/*.test.mjs"],
    css: false,
    // 30 s: a whole-App test can exceed the 5 s default on a loaded box while passing alone; a real hang still fails.
    testTimeout: 30_000,
    // 30 s: setup and teardown wait on the same loaded workers; a stuck hook still fails instead of flaking.
    hookTimeout: 30_000,
    // A 592-file suite on a 32-core box defaulted to enough jsdom workers that heavy files timed out
    // (12 failures at 5 s in a full run while the same files pass alone; 7029/7029 with 8 workers).
    // Cap the pool so `npm test` is deterministic on big machines; CI's runner already has fewer cores.
    maxWorkers: Math.max(2, Math.min(8, availableParallelism() - 1)),
  },
}));
