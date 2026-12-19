// Option B per-instance browser sign-in for Cursor / Grok Build (@cursor/sdk 1.5.5).
// Supports per-instance credential isolation (0o700 dir / 0o600 auth.json), opt-in CURSOR_API_KEY,
// auth/status, auth/login, auth/logout, and auth/cancel. Never returns or logs an API key or token.

import { chmod, mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import path from "node:path";

const INSTANCE_ID_RE = /^[A-Za-z0-9._-]{1,128}$/;

function authError(name, message, kind) {
  return Object.assign(new Error(message), { name, kind });
}

function nonEmpty(value) {
  return typeof value === "string" && value.trim() !== "" ? value.trim() : undefined;
}

export function validateInstanceId(instanceId) {
  if (instanceId === undefined || instanceId === null || instanceId === "") return undefined;
  if (typeof instanceId !== "string" || !INSTANCE_ID_RE.test(instanceId) || instanceId === "." || instanceId === "..") {
    throw authError("InvalidRequest", "instanceId must be 1 to 128 safe path characters.", "invalid_request");
  }
  return instanceId;
}

export function resolveInstanceAuthPath({ instanceId, stateDir, env = process.env, homeDir } = {}) {
  const safeId = validateInstanceId(instanceId);
  if (stateDir !== undefined) {
    if (typeof stateDir !== "string" || !path.isAbsolute(stateDir)) {
      throw authError("InvalidRequest", "stateDir must be an absolute path.", "invalid_request");
    }
    return path.join(stateDir, "auth.json");
  }
  const base =
    nonEmpty(env.ORBYN_CURSOR_AUTH_DIR) ??
    path.join(homeDir ?? nonEmpty(env.HOME) ?? nonEmpty(env.USERPROFILE) ?? homedir(), ".cursor", "sdk", "orbyn");
  return path.join(base, "instances", safeId ?? "default", "auth.json");
}

async function ensurePrivateDir(dirPath) {
  await mkdir(dirPath, { recursive: true, mode: 0o700 });
  if (process.platform !== "win32") {
    await chmod(dirPath, 0o700).catch(() => {});
  }
}

class LocalFileCredentialStore {
  constructor(filePath) {
    this.path = filePath;
  }

  async load() {
    let raw;
    try {
      raw = await readFile(this.path, "utf8");
    } catch (err) {
      if (err?.code === "ENOENT") return undefined;
      throw err;
    }
    let parsed;
    try {
      parsed = JSON.parse(raw);
    } catch {
      return undefined;
    }
    if (
      typeof parsed !== "object" ||
      parsed === null ||
      parsed.version !== 1 ||
      typeof parsed.apiKey !== "string" ||
      parsed.apiKey === ""
    ) {
      return undefined;
    }
    return parsed;
  }

  async save(credentials) {
    const dir = path.dirname(this.path);
    await ensurePrivateDir(dir);
    const tmp = `${this.path}.tmp-${process.pid}-${Date.now()}`;
    await writeFile(tmp, `${JSON.stringify(credentials, null, 2)}\n`, { mode: 0o600 });
    if (process.platform !== "win32") {
      await chmod(tmp, 0o600).catch(() => {});
    }
    await rename(tmp, this.path);
  }

  async clear() {
    await rm(this.path, { force: true });
  }
}

class MemoryCredentialStore {
  constructor() {
    this._credentials = undefined;
  }
  async load() {
    return this._credentials;
  }
  async save(credentials) {
    this._credentials = credentials;
  }
  async clear() {
    this._credentials = undefined;
  }
}

function makeFileStore(sdkModule, filePath) {
  if (typeof sdkModule?.FileCredentialStore === "function") {
    return new sdkModule.FileCredentialStore(filePath);
  }
  return new LocalFileCredentialStore(filePath);
}

function makeMemoryStore(sdkModule) {
  if (typeof sdkModule?.InMemoryCredentialStore === "function") {
    return new sdkModule.InMemoryCredentialStore();
  }
  return new MemoryCredentialStore();
}

function isUnexpired(credentials, now) {
  if (!credentials || typeof credentials.apiKey !== "string" || credentials.apiKey === "") return false;
  if (typeof credentials.apiKeyExpiresAtMs === "number" && credentials.apiKeyExpiresAtMs <= now()) return false;
  return true;
}

function classifyLoginError(cause) {
  const message = typeof cause?.message === "string" ? cause.message : String(cause ?? "");
  if (cause?.name === "AbortError" || /abort|cancel/i.test(message)) {
    return authError("AbortError", "Cursor sign-in was cancelled.", "cancelled");
  }
  if (message.startsWith("Login succeeded, but creating an SDK API key failed")) {
    return authError(
      "CursorAuthError",
      "Cursor signed you in but could not create an API key. Your team settings may restrict API keys; ask a team admin or configure CURSOR_API_KEY.",
      "auth",
    );
  }
  if (message.startsWith("Login failed or timed out")) {
    return authError(
      "CursorAuthError",
      "Cursor sign-in failed or timed out. Check network connectivity and try signing in again.",
      "auth",
    );
  }
  return authError("CursorAuthError", "Cursor sign-in failed. Start sign-in again.", "auth");
}

export function createCursorAuthManager({ loadSdk, env = process.env, now = Date.now, homeDir } = {}) {
  const activeLogins = new Map(); // flowKey -> { controller, requestId, loginUrl }

  const envApiKey = () => nonEmpty(env.CURSOR_API_KEY);
  const flowKeyOf = (opts = {}) => opts.stateDir ?? validateInstanceId(opts.instanceId) ?? "default";

  async function resolveApiKey(opts = {}) {
    const callEnv = opts.env ?? env;
    const fromEnv = nonEmpty(callEnv.CURSOR_API_KEY);
    if (fromEnv) return fromEnv;
    const authPath = resolveInstanceAuthPath({ ...opts, env: callEnv, homeDir });
    const sdkModule = await loadSdk().catch(() => undefined);
    const store = makeFileStore(sdkModule, authPath);
    const credentials = await store.load().catch(() => undefined);
    return isUnexpired(credentials, now) ? credentials.apiKey : undefined;
  }

  async function authStatus(opts = {}) {
    const instanceId = validateInstanceId(opts.instanceId);
    const fromEnv = envApiKey();
    if (fromEnv) {
      return {
        status: "api_key",
        source: "env",
        ...(instanceId ? { instanceId } : {}),
      };
    }
    const active = activeLogins.get(flowKeyOf(opts));
    if (active) {
      return {
        status: "pending",
        source: "browser",
        ...(active.loginUrl ? { loginUrl: active.loginUrl } : {}),
        ...(instanceId ? { instanceId } : {}),
      };
    }
    const authPath = resolveInstanceAuthPath({ ...opts, env, homeDir });
    const sdkModule = await loadSdk().catch(() => undefined);
    const store = makeFileStore(sdkModule, authPath);

    if (typeof sdkModule?.Cursor?.auth?.status === "function") {
      const sdkStatus = await sdkModule.Cursor.auth.status({ store });
      if (sdkStatus?.status === "logged-in") {
        return {
          status: "logged_in",
          source: "browser",
          ...(nonEmpty(sdkStatus.backendUrl) ? { backendUrl: sdkStatus.backendUrl } : {}),
          ...(nonEmpty(sdkStatus.email) ? { email: sdkStatus.email } : {}),
          ...(typeof sdkStatus.apiKeyExpiresAtMs === "number" ? { apiKeyExpiresAtMs: sdkStatus.apiKeyExpiresAtMs } : {}),
          ...(instanceId ? { instanceId } : {}),
        };
      }
      return {
        status: "logged_out",
        source: "none",
        ...(instanceId ? { instanceId } : {}),
      };
    }

    const credentials = await store.load().catch(() => undefined);
    if (isUnexpired(credentials, now)) {
      return {
        status: "logged_in",
        source: "browser",
        ...(nonEmpty(credentials.backendUrl) ? { backendUrl: credentials.backendUrl } : {}),
        ...(nonEmpty(credentials.email) ? { email: credentials.email } : {}),
        ...(typeof credentials.apiKeyExpiresAtMs === "number" ? { apiKeyExpiresAtMs: credentials.apiKeyExpiresAtMs } : {}),
        ...(instanceId ? { instanceId } : {}),
      };
    }
    return {
      status: "logged_out",
      source: "none",
      ...(instanceId ? { instanceId } : {}),
    };
  }

  async function authLogin(opts = {}) {
    const instanceId = validateInstanceId(opts.instanceId);
    if (envApiKey()) {
      throw authError(
        "InvalidRequest",
        "Remove CURSOR_API_KEY from the environment before using browser sign-in.",
        "invalid_request",
      );
    }
    const key = flowKeyOf(opts);
    if (activeLogins.has(key)) {
      throw authError("AuthInProgress", "A Cursor sign-in is already in progress for this instance.", "invalid_request");
    }

    const sdkModule = await loadSdk();
    const loginFn = sdkModule?.Cursor?.auth?.login;
    if (typeof loginFn !== "function") {
      throw authError("UnsupportedRequest", "This Cursor SDK version does not support browser sign-in.", "unsupported");
    }

    const authPath = resolveInstanceAuthPath({ ...opts, env, homeDir });
    const pendingStore = makeMemoryStore(sdkModule);
    const targetStore = makeFileStore(sdkModule, authPath);
    const controller = new AbortController();
    const activeEntry = { controller, requestId: opts.requestId, loginUrl: undefined };
    activeLogins.set(key, activeEntry);

    try {
      const loginResult = await loginFn({
        openBrowser: opts.openBrowser === true,
        store: pendingStore,
        signal: controller.signal,
        apiKeyName: nonEmpty(opts.apiKeyName) ?? (instanceId ? `Orbyn (${instanceId})` : "Orbyn"),
        ...(typeof opts.apiKeyTtlMs === "number" ? { apiKeyTtlMs: opts.apiKeyTtlMs } : {}),
        ...(nonEmpty(opts.backendUrl) ? { backendUrl: opts.backendUrl } : {}),
        ...(nonEmpty(opts.websiteUrl) ? { websiteUrl: opts.websiteUrl } : {}),
        onLoginUrl: (url) => {
          if (!controller.signal.aborted) {
            activeEntry.loginUrl = nonEmpty(url);
            if (typeof opts.onLoginUrl === "function") {
              opts.onLoginUrl(url);
            }
          }
        },
      });

      if (controller.signal.aborted) {
        throw authError("AbortError", "Cursor sign-in was cancelled.", "cancelled");
      }

      const stored = (await pendingStore.load()) ?? (nonEmpty(loginResult?.apiKey)
        ? {
            version: 1,
            backendUrl: nonEmpty(opts.backendUrl) ?? nonEmpty(env.CURSOR_BACKEND_URL) ?? "https://api2.cursor.sh",
            apiKey: loginResult.apiKey,
            ...(nonEmpty(loginResult.email) ? { email: loginResult.email } : {}),
            ...(typeof loginResult.apiKeyExpiresAtMs === "number" ? { apiKeyExpiresAtMs: loginResult.apiKeyExpiresAtMs } : {}),
            createdAtMs: now(),
          }
        : undefined);

      if (!stored || !nonEmpty(stored.apiKey)) {
        throw authError("CursorAuthError", "Cursor sign-in did not return credentials.", "auth");
      }

      await ensurePrivateDir(path.dirname(authPath));
      await targetStore.save(stored);
      if (process.platform !== "win32") {
        await chmod(authPath, 0o600);
      }

      return {
        status: "logged_in",
        source: "browser",
        ...(nonEmpty(stored.backendUrl) ? { backendUrl: stored.backendUrl } : {}),
        ...(nonEmpty(stored.email ?? loginResult?.email) ? { email: stored.email ?? loginResult.email } : {}),
        ...(typeof (stored.apiKeyExpiresAtMs ?? loginResult?.apiKeyExpiresAtMs) === "number"
          ? { apiKeyExpiresAtMs: stored.apiKeyExpiresAtMs ?? loginResult.apiKeyExpiresAtMs }
          : {}),
        ...(instanceId ? { instanceId } : {}),
      };
    } catch (cause) {
      if (cause?.kind === "cancelled" || cause?.kind === "invalid_request" || cause?.kind === "unsupported") {
        throw cause;
      }
      throw classifyLoginError(cause);
    } finally {
      activeLogins.delete(key);
    }
  }

  async function authLogout(opts = {}) {
    const instanceId = validateInstanceId(opts.instanceId);
    const key = flowKeyOf(opts);
    const active = activeLogins.get(key);
    if (active) {
      active.controller.abort();
      activeLogins.delete(key);
    }
    const authPath = resolveInstanceAuthPath({ ...opts, env, homeDir });
    const sdkModule = await loadSdk().catch(() => undefined);
    const store = makeFileStore(sdkModule, authPath);
    if (typeof sdkModule?.Cursor?.auth?.logout === "function") {
      await sdkModule.Cursor.auth.logout({ store });
    } else {
      await store.clear();
    }
    return {
      status: "logged_out",
      cleared: true,
      ...(instanceId ? { instanceId } : {}),
    };
  }

  function authCancel(opts = {}) {
    if (opts.requestId !== undefined) {
      for (const [key, entry] of activeLogins.entries()) {
        if (entry.requestId === opts.requestId) {
          entry.controller.abort();
          activeLogins.delete(key);
          return { cancelled: true };
        }
      }
    }
    const key = flowKeyOf(opts);
    const entry = activeLogins.get(key);
    if (!entry) return { cancelled: false };
    entry.controller.abort();
    activeLogins.delete(key);
    return { cancelled: true };
  }

  function close() {
    for (const entry of activeLogins.values()) {
      entry.controller.abort();
    }
    activeLogins.clear();
  }

  return {
    resolveApiKey,
    authStatus,
    authLogin,
    authLogout,
    authCancel,
    close,
  };
}
