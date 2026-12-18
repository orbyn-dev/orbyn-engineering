// Pure helpers for scripts/updater-e2e-macos.mjs and scripts/updater-e2e-windows.mjs. No
// builds, files, processes or network: the test file can run on any machine.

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

/**
 * The NSIS setup and the updater artifact a Windows bundle directory holds for one version.
 *
 * Tauri names them `<product>_<version>_<arch>-setup.exe` and its `.sig`, but the product name here
 * is the throwaway one and the arch suffix is Tauri's, so match on what the files are rather than on
 * a fixed name. A bundler that zips the installer instead (`...-setup.nsis.zip`, the shape earlier
 * Tauri versions published) is honoured too, so a CLI bump does not break the harness. The
 * signature's existence is the caller's check, so its message can name the path it expected.
 */
export function windowsBundle(names, version) {
  if (!Array.isArray(names)) throw new Error("windowsBundle needs the bundle directory listing.");
  if (typeof version !== "string" || !version.trim()) throw new Error("windowsBundle needs a version.");
  const tagged = names.filter((name) => typeof name === "string" && name.includes(`_${version.trim()}_`));
  const setup = tagged.filter((name) => name.endsWith("-setup.exe"));
  const found = names.length ? names.join(", ") : "an empty directory";
  if (setup.length !== 1) {
    throw new Error(`expected one NSIS setup for ${version} in ${found}, found ${setup.length}.`);
  }
  // Tauri 2 serves the setup itself as the update: the plugin writes raw installer bytes to a temp
  // `.exe` and runs them, and only unzips when the payload is a zip.
  const zipped = tagged.filter((name) => name.endsWith(".zip") && name.includes("setup"));
  if (zipped.length > 1) {
    throw new Error(`expected at most one zipped updater archive for ${version} in ${found}, found ${zipped.length}.`);
  }
  const artifact = zipped[0] ?? setup[0];
  return { setup: setup[0], artifact, signature: `${artifact}.sig` };
}

/**
 * Whether a Windows file version names `version`.
 *
 * The PE version resource pads to four numbers, so a 0.1.1 build can report `0.1.1` or `0.1.1.0`:
 * only the numbers the release states are compared, and trailing zeros are the same version.
 */
export function namesVersion(text, version) {
  if (typeof text !== "string" || typeof version !== "string") return false;
  const numbers = (value) => value.match(/\d+/g)?.map(Number) ?? [];
  const reported = numbers(text);
  const wanted = numbers(version);
  if (wanted.length === 0 || reported.length < wanted.length) return false;
  if (wanted.some((part, index) => reported[index] !== part)) return false;
  return reported.slice(wanted.length).every((part) => part === 0);
}

/**
 * The sandbox ORBYN_* variables an elevated NSIS relaunch must inherit.
 *
 * An elevated NSIS installer restarts the app through CreateProcessWithTokenW with a NULL
 * environment, which Windows builds from the user profile instead of this process. The harness
 * writes these values to the user profile for the case (and restores them afterwards); every
 * other variable is left to the real profile.
 */
export function relaunchUserEnv(environment) {
  const set = {};
  for (const [name, value] of Object.entries(environment ?? {})) {
    if (name.startsWith("ORBYN_") && typeof value === "string") set[name] = value;
  }
  return set;
}

/** The snapshot must outlive setup, the case and every cleanup step. */
export async function withRelaunchEnvironment(read, replace, sandbox, run) {
  const original = read();
  try {
    replace(sandbox);
    return await run();
  } finally {
    replace(original);
    const restored = read();
    if (Object.keys(restored).length !== Object.keys(original).length ||
        Object.keys(original).some(key => restored[key] !== original[key])) {
      throw new Error("Relaunch environment restoration failed");
    }
  }
}
