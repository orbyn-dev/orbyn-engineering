/** What the desktop shell hands a page: the Tauri bridge the window has. Only `shell.ts` and `personKey.ts` read it. */
export type Bridge = { invoke?: (command: string, args?: Record<string, unknown>) => unknown };

export const bridge = (): Bridge | undefined => (window as unknown as { __TAURI_INTERNALS__?: Bridge }).__TAURI_INTERNALS__;

/** Invokes a Tauri bridge command when running inside the desktop shell, returning `null` if unavailable or on error. */
export async function invokeBridge(command: string, args?: Record<string, unknown>): Promise<unknown> {
  const internals = typeof window === "undefined" ? undefined : bridge();
  if (typeof internals?.invoke !== "function") return null;
  try {
    return await Promise.resolve(internals.invoke.call(internals, command, args));
  } catch {
    return null;
  }
}
