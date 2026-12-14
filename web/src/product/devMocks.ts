/**
 * Dev/preview-only mock loader registry.
 *
 * Production builds define `__ORBYN_PREVIEWS__` as `false`, so nothing registers loaders and
 * `loadDevMock` always resolves `null`. In dev and test runs, the bootstrap root registers lazy
 * loaders from `web/mock/`, keeping `web/src/features/` free of direct `mock/` imports.
 */

export type DevMockName =
  | "attachments"
  | "attention"
  | "commandBlocks"
  | "crewDashboard"
  | "cursorThread"
  | "deviceScreens"
  | "devices"
  | "earlier"
  | "engineHost"
  | "issues"
  | "library"
  | "repos"
  | "snapshot";

export type DevMockLoader = () => Promise<unknown>;
export type DevMockRegistry = Partial<Record<DevMockName, DevMockLoader>>;

let registry: DevMockRegistry | null = null;
const waiters: Array<() => void> = [];

/** Registers lazy mock loaders from the dev/preview bootstrap root or test setup. */
export function registerDevMocks(loaders: DevMockRegistry): void {
  registry = { ...registry, ...loaders };
  while (waiters.length > 0) waiters.shift()?.();
}

/** Loads a registered dev/preview mock module, or resolves `null` when unavailable. */
export async function loadDevMock<T>(name: DevMockName): Promise<T | null> {
  if (!__ORBYN_PREVIEWS__) return null;
  if (!registry) {
    await new Promise<void>((resolve) => {
      const done = () => {
        clearTimeout(timer);
        const idx = waiters.indexOf(done);
        if (idx >= 0) waiters.splice(idx, 1);
        resolve();
      };
      const timer = setTimeout(done, 2_000);
      waiters.push(done);
    });
  }
  const loader = registry?.[name];
  if (!loader) return null;
  return (await loader()) as T;
}
