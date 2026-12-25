import type { AppConsentGrant, RunningDesktopApp } from "../../../api/types";
import type { PermissionPane } from "../state/permissionsBridge";

export const PERMISSION_PANES: readonly { pane: PermissionPane; label: string; detail: string }[] = [
  { pane: "accessibility", label: "Accessibility", detail: "Required to inspect UI elements and dispatch consented actions." },
  { pane: "screen_recording", label: "Screen Recording", detail: "Required for visual observation and guidance overlays." },
  { pane: "microphone", label: "Microphone", detail: "Optional audio input check; Streaming Voice works independently." },
];

const REVERSE_DNS_TLDS = new Set([
  "com",
  "org",
  "net",
  "io",
  "app",
  "dev",
  "co",
  "edu",
  "gov",
  "ai",
  "me",
  "sh",
  "xyz",
]);

const GENERIC_PRODUCT_SUFFIXES = new Set([
  "app",
  "client",
  "desktop",
  "electron",
  "helper",
  "mac",
  "macos",
  "main",
  "win",
  "windows",
]);

export function safeImageDataUrl(value?: string | null): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.startsWith("data:image/") ? trimmed : null;
}

function looksLikeReverseDns(value: string): boolean {
  const parts = value.trim().split(".").filter(Boolean);
  return parts.length >= 3 && REVERSE_DNS_TLDS.has(parts[0]!.toLowerCase());
}

function formatToken(token: string): string {
  const trimmed = token.trim();
  if (!trimmed) return "";
  // Preserve mixed-case / uppercase tokens like Chrome, VSCode, iTerm2, Safari.
  if (/[A-Z]/.test(trimmed)) return trimmed;
  return trimmed[0]!.toUpperCase() + trimmed.slice(1);
}

function humanizeBundleOrAumid(bundleOrAumid: string): string {
  const trimmed = bundleOrAumid.trim();
  if (!trimmed) return "Desktop App";

  // Windows AUMID format: Publisher.AppName_hash!App
  const withoutEntry = trimmed.split("!")[0] ?? trimmed;
  const withoutHash = withoutEntry.replace(/_[a-z0-9]{10,}$/i, "");

  const dotParts = withoutHash.split(".").filter(Boolean);
  let selected: string[];
  if (dotParts.length >= 3 && REVERSE_DNS_TLDS.has(dotParts[0]!.toLowerCase())) {
    const productParts = dotParts.slice(2);
    if (
      productParts.length === 1 &&
      GENERIC_PRODUCT_SUFFIXES.has(productParts[0]!.toLowerCase())
    ) {
      selected = [dotParts[1]!];
    } else {
      selected = productParts;
    }
  } else if (dotParts.length >= 2) {
    selected = [dotParts[dotParts.length - 1]!];
  } else {
    selected = [withoutHash];
  }

  const words = selected
    .flatMap((part) => part.split(/[-_]+/))
    .map(formatToken)
    .filter(Boolean);

  return words.join(" ") || trimmed;
}

function findMatchingRunningApp(
  bundleOrAumid: string,
  runningApps?: readonly RunningDesktopApp[],
  appId?: string,
): RunningDesktopApp | undefined {
  if (!runningApps || runningApps.length === 0) return undefined;
  const keys = new Set(
    [bundleOrAumid, appId]
      .map((value) => value?.trim().toLowerCase())
      .filter((value): value is string => Boolean(value)),
  );
  if (keys.size === 0) return undefined;
  return runningApps.find((app) => {
    const idKey = app.id.trim().toLowerCase();
    const bundleKey = app.bundle_id?.trim().toLowerCase();
    return keys.has(idKey) || (bundleKey ? keys.has(bundleKey) : false);
  });
}

/**
 * Derives a clean, human-readable app title for a consent row by enriching with
 * running app metadata and humanizing raw reverse-DNS bundle IDs / AUMIDs.
 */
export function formatAppDisplayName(
  bundleOrAumid: string,
  displayName?: string | null,
  runningApps?: readonly RunningDesktopApp[],
): string {
  const matched = findMatchingRunningApp(bundleOrAumid, runningApps);
  const runningName = matched?.name?.trim() ?? "";
  if (
    runningName &&
    runningName.toLowerCase() !== bundleOrAumid.trim().toLowerCase() &&
    !looksLikeReverseDns(runningName)
  ) {
    return runningName;
  }

  const rawName = displayName?.trim() ?? "";
  if (
    rawName &&
    rawName.toLowerCase() !== bundleOrAumid.trim().toLowerCase() &&
    !looksLikeReverseDns(rawName)
  ) {
    return rawName;
  }

  return humanizeBundleOrAumid(bundleOrAumid || rawName);
}

export interface ResolvedGrantDisplay {
  displayName: string;
  iconDataUrl: string | null;
  monogram: string;
  showSubline: boolean;
}

/** Enriches a stored `AppConsentGrant` with friendly display name, monogram, and running-app icon. */
export function resolveGrantDisplay(
  grant: AppConsentGrant,
  runningApps?: readonly RunningDesktopApp[],
): ResolvedGrantDisplay {
  const matched = findMatchingRunningApp(grant.bundle_or_aumid, runningApps, grant.app_id);
  const displayName = formatAppDisplayName(
    grant.bundle_or_aumid || grant.app_id,
    grant.display_name,
    matched ? [matched] : runningApps,
  );
  const iconDataUrl =
    safeImageDataUrl(grant.icon_data_url) ?? safeImageDataUrl(matched?.icon_data_url);
  const firstAlnum = displayName.match(/[A-Za-z0-9]/)?.[0] ?? displayName.trim().slice(0, 1);
  const monogram = (firstAlnum || "?").toUpperCase();
  const bundle = grant.bundle_or_aumid.trim();
  const showSubline =
    bundle.length > 0 && bundle.toLowerCase() !== displayName.trim().toLowerCase();

  return { displayName, iconDataUrl, monogram, showSubline };
}
