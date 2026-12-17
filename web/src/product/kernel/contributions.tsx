import { createElement, type ComponentType, type JSX } from "react";

/**
 * Static compiled frontend contributions for the Kernel pilot.
 *
 * A feature registers its existing compiled component under a stable view id when its module is
 * evaluated; a call site resolves that id through `KernelView`, which falls back to the feature's
 * legacy import when the id is not registered and renders nothing when neither exists. Nothing is
 * loaded from the network and no user-supplied script can register a view. Duplicate or malformed
 * ids throw at module evaluation, which fails the build/startup rather than silently shadowing.
 */

// Mirrors the Rust descriptor identity rule: starts and ends alphanumeric, lowercase letters,
// digits, ".", "-" or "_" inside. Keeps a Rust-valid client_view id from failing at startup.
const VIEW_ID = /^[a-z0-9]([a-z0-9._-]*[a-z0-9])?$/;
const MAX_VIEW_ID = 96;
const views = new Map<string, ComponentType<Record<string, unknown>>>();

/** Registers a compiled view for a stable Kernel view id. Duplicate ids are refused. */
export function registerView<P extends object>(id: string, component: ComponentType<P>): void {
  if (!VIEW_ID.test(id) || id.length > MAX_VIEW_ID) {
    throw new Error(`Invalid Kernel view id: ${id}`);
  }
  if (views.has(id)) {
    throw new Error(`Kernel view ${id} is already registered.`);
  }
  views.set(id, component as unknown as ComponentType<Record<string, unknown>>);
}

/** Whether a compiled view is registered under this stable id. */
export function viewRegistered(id: string): boolean {
  return views.has(id);
}

/**
 * Resolves a stable view id to its registered compiled component, else to the feature's legacy
 * import passed as `fallback`, else renders nothing. Navigation, focus and theming stay with the
 * existing shell; this only selects the compiled component.
 */
export function KernelView<P extends object>({
  id,
  fallback: Fallback,
  ...props
}: { id: string; fallback?: ComponentType<P> } & P): JSX.Element | null {
  const View = (views.get(id) as ComponentType<P> | undefined) ?? Fallback;
  return View ? createElement(View, props as P) : null;
}
