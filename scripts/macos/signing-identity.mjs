export const MACOS_SIGNING_IDENTITY_ENV = "ORBYN_MACOS_SIGNING_IDENTITY";
export const AD_HOC_SIGNING_IDENTITY = "-";

const CONTROL_CHARS_RE = /[\u0000-\u001f\u007f]/;

/** Validates an explicit macOS code-signing identity string. */
export function validateMacOsSigningIdentity(raw, sourceLabel = MACOS_SIGNING_IDENTITY_ENV) {
  if (typeof raw !== "string") {
    throw new Error(`${sourceLabel} must be a non-empty string (e.g. "Orbyn Local Dev" or "-").`);
  }
  if (CONTROL_CHARS_RE.test(raw)) {
    throw new Error(
      `${sourceLabel} contains NUL, CR, LF, or control characters; provide a single-line certificate name, SHA-1 hash, or "-".`,
    );
  }
  const identity = raw.trim();
  if (!identity) {
    throw new Error(
      `${sourceLabel} cannot be empty or whitespace-only; unset it for ad-hoc ("-") signing or provide a valid macOS Code Signing certificate name.`,
    );
  }
  if (identity !== AD_HOC_SIGNING_IDENTITY && identity.startsWith("-")) {
    throw new Error(
      `${sourceLabel} cannot start with "-" (got "${identity}"); use "-" for ad-hoc signing or pass a valid certificate name or SHA-1 hash.`,
    );
  }
  return { identity, isAdHoc: identity === AD_HOC_SIGNING_IDENTITY };
}

/** Resolves `ORBYN_MACOS_SIGNING_IDENTITY` from `env`, defaulting to ad-hoc `"-"` when unset. */
export function resolveMacOsSigningIdentity(env = process.env) {
  const raw = env?.[MACOS_SIGNING_IDENTITY_ENV];
  if (raw === undefined) return { identity: AD_HOC_SIGNING_IDENTITY, isAdHoc: true };
  return validateMacOsSigningIdentity(raw, MACOS_SIGNING_IDENTITY_ENV);
}
