// Pure helpers for scripts/updater-e2e-macos.mjs. No builds, files, processes or
// network: the test file can run on any machine.

/** The static Tauri updater manifest shape this e2e serves over loopback http. */
export function latestManifest({ version, notes = "", pubDate, signature, url, target = "darwin-aarch64" }) {
  if (typeof version !== "string" || !version.trim()) throw new Error("latestManifest needs a version.");
  if (typeof pubDate !== "string" || !pubDate.trim()) throw new Error("latestManifest needs a pub_date.");
  if (typeof signature !== "string" || !signature.trim()) throw new Error("latestManifest needs a signature.");
  if (typeof target !== "string" || !target.trim()) throw new Error("latestManifest needs a platform target.");
  if (typeof notes !== "string") throw new Error("latestManifest notes must be a string.");
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    throw new Error("latestManifest needs an absolute archive URL.");
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new Error("the archive URL must be http or https.");
  }
  return {
    version: version.trim(),
    notes,
    pub_date: pubDate.trim(),
    platforms: {
      [target.trim()]: { signature: signature.trim(), url: parsed.href },
    },
  };
}

function decodeXml(value) {
  return value.replace(/&(#x[0-9a-f]+|#\d+|amp|lt|gt|quot|apos);/gi, (_, entity) => {
    const named = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };
    if (Object.hasOwn(named, entity.toLowerCase())) return named[entity.toLowerCase()];
    if (entity[0] === "#") {
      const code = entity[1].toLowerCase() === "x" ? Number.parseInt(entity.slice(2), 16) : Number(entity.slice(1));
      return Number.isFinite(code) ? String.fromCodePoint(code) : _;
    }
    return _;
  });
}

/** One string value from an XML Info.plist, by key. Undefined when the key is absent. */
export function readPlistString(plist, key) {
  if (typeof plist !== "string") throw new Error("readPlistString needs the plist text.");
  if (typeof key !== "string" || !key) throw new Error("readPlistString needs a key.");
  const escaped = key.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = new RegExp(`<key>\\s*${escaped}\\s*</key>\\s*<string>([\\s\\S]*?)</string>`).exec(plist);
  return match ? decodeXml(match[1]).trim() : undefined;
}

/** The version a built or installed .app reports. */
export function shortVersion(plist) {
  return readPlistString(plist, "CFBundleShortVersionString");
}

/** The executable name inside a .app, so a launch never guesses from a directory listing. */
export function executableName(plist) {
  return readPlistString(plist, "CFBundleExecutable");
}

/** The version the relaunched service reports through GET /api/info. */
export function serviceVersion(info) {
  if (!info || typeof info !== "object" || typeof info.version !== "string" || !info.version.trim()) {
    throw new Error("GET /api/info did not report a version.");
  }
  return info.version.trim();
}

/** True when `message` is the updater plugin refusing an artifact signature (wrong key), not a transport or download failure. */
export function isSignatureRejection(message) {
  return typeof message === "string" && /signature was created with a different key|signature verification failed|unexpected key id/i.test(message);
}

/** True when `message` is the shell's version binding refusing a release signed for `signed` but announced as `announced`. */
export function isVersionBindingRejection(message, signed, announced) {
  if (typeof message !== "string") return false;
  const escape = (text) => String(text).replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`signed for version ${escape(signed)} but the update endpoint announced version ${escape(announced)}`).test(message);
}
