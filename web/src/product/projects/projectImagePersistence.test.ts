// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { StoredProjectImage } from "./projectImagePersistence";

/**
 * The persistence layer is optional browser storage, so its tests run against a
 * small in-memory IndexedDB: one store keyed by `key`, asynchronous requests and
 * transactions, cursors for a project purge, and switches for the failures a
 * browser can report (blocked/error/timeout, a refusing transaction).
 */
type OpenMode = "ok" | "error" | "blocked" | "throw" | "hang";

class FakeRequest<T = unknown> {
  result!: T;
  onsuccess: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onblocked: (() => void) | null = null;
  onupgradeneeded: (() => void) | null = null;
}

class FakeTransaction {
  oncomplete: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onabort: (() => void) | null = null;
  aborted = false;
  private pending = 0;
  private finished = false;
  private readonly stores = new Map<string, FakeObjectStore>();

  constructor(private readonly database: FakeDatabase, private readonly refuse: boolean) {
    queueMicrotask(() => this.completeIfIdle());
  }

  objectStore(name: string): FakeObjectStore {
    let store = this.stores.get(name);
    if (!store) {
      store = new FakeObjectStore(this, this.database.store(name));
      this.stores.set(name, store);
    }
    return store;
  }

  schedule(run: () => void) {
    this.pending += 1;
    queueMicrotask(() => {
      if (this.aborted) {
        this.pending -= 1;
        return;
      }
      try {
        if (this.refuse) {
          this.aborted = true;
          this.onerror?.();
          return;
        }
        run();
      } catch {
        this.aborted = true;
        this.onerror?.();
      } finally {
        if (!this.refuse) this.pending -= 1;
        this.completeIfIdle();
      }
    });
  }

  abort() {
    this.aborted = true;
    this.onabort?.();
  }

  private completeIfIdle() {
    if (this.finished || this.aborted || this.pending > 0) return;
    this.finished = true;
    queueMicrotask(() => this.oncomplete?.());
  }
}

class FakeObjectStore {
  constructor(private readonly transaction: FakeTransaction, private readonly values: Map<string, unknown>) {}

  get(key: string): FakeRequest<unknown> {
    const request = new FakeRequest<unknown>();
    this.transaction.schedule(() => {
      request.result = this.values.get(key);
      request.onsuccess?.();
    });
    return request;
  }

  getAll(): FakeRequest<unknown[]> {
    const request = new FakeRequest<unknown[]>();
    this.transaction.schedule(() => {
      request.result = [...this.values.values()];
      request.onsuccess?.();
    });
    return request;
  }

  put(value: unknown): FakeRequest<string> {
    const request = new FakeRequest<string>();
    this.transaction.schedule(() => {
      const key = (value as { key: string }).key;
      this.values.set(key, value);
      request.result = key;
      request.onsuccess?.();
    });
    return request;
  }

  delete(key: string): FakeRequest<undefined> {
    const request = new FakeRequest<undefined>();
    this.transaction.schedule(() => {
      this.values.delete(key);
      request.onsuccess?.();
    });
    return request;
  }

  clear(): FakeRequest<undefined> {
    const request = new FakeRequest<undefined>();
    this.transaction.schedule(() => {
      this.values.clear();
      request.onsuccess?.();
    });
    return request;
  }

  openCursor(): FakeRequest<{ value: unknown; delete(): void; continue(): void } | null> {
    const request = new FakeRequest<{ value: unknown; delete(): void; continue(): void } | null>();
    let index = 0;
    const step = () => this.transaction.schedule(() => {
      const entry = [...this.values.entries()][index++];
      if (!entry) {
        request.result = null;
        request.onsuccess?.();
        return;
      }
      request.result = {
        value: entry[1],
        delete: () => this.values.delete(entry[0]),
        continue: step,
      };
      request.onsuccess?.();
    });
    step();
    return request;
  }
}

class FakeDatabase {
  onversionchange: (() => void) | null = null;
  onclose: (() => void) | null = null;
  closed = false;
  private readonly stores = new Map<string, Map<string, unknown>>();

  constructor(private readonly owner: FakeIndexedDB) {}

  createObjectStore(name: string): void {
    if (!this.stores.has(name)) this.stores.set(name, new Map());
  }

  store(name: string): Map<string, unknown> {
    const store = this.stores.get(name);
    if (!store) throw new Error(`No store ${name}.`);
    return store;
  }

  transaction(name: string, _mode: string): FakeTransaction {
    if (this.closed) throw new DOMException("The connection is closed.", "InvalidStateError");
    this.store(name);
    const transaction = new FakeTransaction(this, this.refuseTransactions);
    this.owner.transactions.push(transaction);
    return transaction;
  }

  refuseTransactions = false;

  close() { this.closed = true; }
  versionChange() { this.onversionchange?.(); }
}

class FakeIndexedDB {
  mode: OpenMode = "ok";
  opens = 0;
  readonly databases = new Map<string, FakeDatabase>();
  /** Every transaction the code opened, so a test can see a cancellation abort one. */
  readonly transactions: FakeTransaction[] = [];

  open(name: string, _version?: number): FakeRequest<FakeDatabase> {
    this.opens += 1;
    if (this.mode === "throw") throw new Error("IndexedDB refused to open.");
    const request = new FakeRequest<FakeDatabase>();
    if (this.mode === "hang") return request;
    queueMicrotask(() => {
      if (this.mode === "error") { request.onerror?.(); return; }
      if (this.mode === "blocked") { request.onblocked?.(); return; }
      let database = this.databases.get(name);
      const fresh = database === undefined;
      if (!database) {
        database = new FakeDatabase(this);
        this.databases.set(name, database);
      }
      database.closed = false;
      request.result = database;
      if (fresh) request.onupgradeneeded?.();
      request.onsuccess?.();
    });
    return request;
  }

  /** The store a test seeds before the code opens the database. */
  ensure(): FakeDatabase {
    let database = this.databases.get("orbyn.project-images");
    if (!database) {
      database = new FakeDatabase(this);
      this.databases.set("orbyn.project-images", database);
    }
    database.createObjectStore("images");
    return database;
  }

  raw(name = "images"): Map<string, unknown> {
    return this.ensure().store(name);
  }
}

const DATA = "data:image/png;base64,AQID";
const revision = "a".repeat(64);
const item = (over: Partial<StoredProjectImage> = {}): StoredProjectImage => ({
  key: "k1", project_id: "p1", revision, data_url: DATA, used_at: 1, ...over,
});

async function load(options: { mode?: OpenMode; present?: boolean } = {}) {
  vi.resetModules();
  const fake = new FakeIndexedDB();
  fake.mode = options.mode ?? "ok";
  vi.stubGlobal("indexedDB", options.present === false ? undefined : fake);
  const module = await import("./projectImagePersistence");
  return { ...module, fake };
}

beforeEach(() => { vi.resetModules(); });
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

describe("bounded project image persistence", () => {
  it("accepts only small, complete image data URLs", async () => {
    const { smallProjectImage } = await load();
    expect(smallProjectImage(DATA)).toBe(true);
    expect(smallProjectImage("data:image/webp;base64,AAAA")).toBe(true);
    expect(smallProjectImage(`data:image/png;base64,${"A".repeat(32748)}`)).toBe(false);
    expect(smallProjectImage("data:text/html;base64,AQID")).toBe(false);
    expect(smallProjectImage("data:image/png;base64,AQID=")).toBe(false);
    expect(smallProjectImage(42)).toBe(false);
    expect(smallProjectImage("data:image/png;base64,")).toBe(false);
  });

  it("stores, previews and removes one image through the browser store", async () => {
    const { fake, storeProjectImage, readStoredProjectImage, deleteStoredProjectImage, clearStoredProjectImages } = await load();
    expect(await storeProjectImage(item())).toBe(true);
    const read = await readStoredProjectImage("k1", "p1");
    expect(read).toMatchObject({ key: "k1", project_id: "p1", revision, data_url: DATA });
    expect(read!.used_at).toBeGreaterThanOrEqual(1);
    expect(await deleteStoredProjectImage("k1", "p1")).toBe(true);
    expect(await readStoredProjectImage("k1", "p1")).toBeNull();
    expect(await storeProjectImage(item({ key: "k2", used_at: 2 }))).toBe(true);
    expect(await clearStoredProjectImages()).toBe(true);
    expect(fake.raw().size).toBe(0);
  });

  it("refuses an item outside the identity, revision and size boundary", async () => {
    const { storeProjectImage } = await load();
    expect(await storeProjectImage(item({ key: "x".repeat(65537) }))).toBe(false);
    expect(await storeProjectImage(item({ project_id: "" }))).toBe(false);
    expect(await storeProjectImage(item({ project_id: "x".repeat(257) }))).toBe(false);
    expect(await storeProjectImage(item({ revision: "short" }))).toBe(false);
    expect(await storeProjectImage(item({ data_url: "data:text/plain;base64,AQID" }))).toBe(false);
    expect(await storeProjectImage(item({ used_at: Number.NaN }))).toBe(false);
    expect(await storeProjectImage(null as unknown as StoredProjectImage)).toBe(false);
  });

  it("is absent, not broken, when the browser offers no IndexedDB", async () => {
    const { storeProjectImage, readStoredProjectImage, deleteStoredProjectImage, purgeStoredProjectImages, clearStoredProjectImages } = await load({ present: false });
    expect(await storeProjectImage(item())).toBe(false);
    expect(await readStoredProjectImage("k1", "p1")).toBeNull();
    expect(await deleteStoredProjectImage("k1", "p1")).toBe(false);
    expect(await purgeStoredProjectImages("p1")).toBe(false);
    expect(await clearStoredProjectImages()).toBe(false);
  });

  it("drops a record whose key, project or shape no longer matches", async () => {
    const { fake, readStoredProjectImage } = await load();
    fake.raw().set("bad", { key: "bad", project_id: "p1", revision: "nope", data_url: DATA, used_at: 1 });
    fake.raw().set("other", item({ key: "other", project_id: "p2" }));
    expect(await readStoredProjectImage("bad", "p1")).toBeNull();
    expect(fake.raw().has("bad")).toBe(false);
    expect(await readStoredProjectImage("other", "p1")).toBeNull();
    expect(fake.raw().has("other")).toBe(false);
  });

  it("bounds the store by entries and by bytes and removes invalid leftovers", async () => {
    const { fake, storeProjectImage } = await load();
    const store = fake.raw();
    store.set("junk", { key: "junk", project_id: "p1" });
    for (let index = 0; index < 140; index += 1) {
      store.set(`old-${index}`, item({ key: `old-${index}`, used_at: index + 1 }));
    }
    expect(await storeProjectImage(item({ key: "newest", used_at: 500 }))).toBe(true);
    expect(store.has("junk")).toBe(false);
    expect(store.has("newest")).toBe(true);
    expect(store.size).toBe(128);
    expect(store.has("old-0")).toBe(false);

    const bytes = fake.raw();
    bytes.clear();
    for (let index = 0; index < 40; index += 1) {
      bytes.set(`large-${index}`, item({ key: `large-${index}`, data_url: `data:image/png;base64,${"A".repeat(32744)}`, used_at: index + 1 }));
    }
    expect(await storeProjectImage(item({ key: "large-new", data_url: `data:image/png;base64,${"A".repeat(32744)}`, used_at: 500 }))).toBe(true);
    expect(bytes.size).toBe(32);
    expect(bytes.has("large-new")).toBe(true);
  });

  it("purges only one project's images and clears every project", async () => {
    const { fake, storeProjectImage, purgeStoredProjectImages, readStoredProjectImage, clearStoredProjectImages } = await load();
    expect(await storeProjectImage(item({ key: "one", project_id: "p1" }))).toBe(true);
    expect(await storeProjectImage(item({ key: "two", project_id: "p2" }))).toBe(true);
    expect(await purgeStoredProjectImages("p1")).toBe(true);
    expect(fake.raw().has("one")).toBe(false);
    expect(fake.raw().has("two")).toBe(true);
    expect(await readStoredProjectImage("two", "p2")).not.toBeNull();
    expect(await clearStoredProjectImages()).toBe(true);
    expect(fake.raw().size).toBe(0);
  });

  it("retries optional storage after open errors, blocks and throws", async () => {
    for (const mode of ["error", "blocked", "throw"] as const) {
      const { fake, storeProjectImage } = await load({ mode });
      expect(await storeProjectImage(item())).toBe(false);
      fake.mode = "ok";
      expect(await storeProjectImage(item())).toBe(true);
      expect(fake.opens).toBe(2);
    }
  });

  it("gives a hanging open its three-second bound", async () => {
    vi.useFakeTimers();
    const { storeProjectImage } = await load({ mode: "hang" });
    const stored = storeProjectImage(item());
    await vi.advanceTimersByTimeAsync(3000);
    await expect(stored).resolves.toBe(false);
  });

  it("reopens after the browser asks it to close the version", async () => {
    const { fake, storeProjectImage, readStoredProjectImage } = await load();
    expect(await storeProjectImage(item())).toBe(true);
    const database = fake.databases.get("orbyn.project-images");
    database?.versionChange();
    expect(database?.closed).toBe(true);
    expect(await readStoredProjectImage("k1", "p1")).not.toBeNull();
    expect(fake.opens).toBe(2);
  });

  it("reopens after an unexpected browser close so a project purge can still finish", async () => {
    const { fake, storeProjectImage, purgeStoredProjectImages, readStoredProjectImage } = await load();
    expect(await storeProjectImage(item())).toBe(true);
    expect(await storeProjectImage(item({ key: "k2", project_id: "p2" }))).toBe(true);
    const connection = fake.ensure();
    const close = connection.onclose;
    connection.close();
    close?.();

    expect(await purgeStoredProjectImages("p1")).toBe(true);
    expect(fake.raw().has("k1")).toBe(false);
    close?.(); // A late notification for the old handle must not evict its replacement.
    expect(await readStoredProjectImage("k2", "p2")).toMatchObject({ data_url: DATA });
    expect(fake.opens).toBe(2);
  });

  it("reports a refusing or throwing transaction without rejecting", async () => {
    const refused = await load();
    // The first operation opens the database so the fake can then refuse every transaction.
    expect(await refused.storeProjectImage(item())).toBe(true);
    const database = refused.fake.databases.get("orbyn.project-images");
    if (!database) throw new Error("The fake database did not open.");
    database.refuseTransactions = true;
    expect(await refused.storeProjectImage(item({ key: "k2" }))).toBe(false);
    expect(await refused.readStoredProjectImage("k1", "p1")).toBeNull();
    expect(await refused.deleteStoredProjectImage("k1", "p1")).toBe(false);
    expect(await refused.purgeStoredProjectImages("p1")).toBe(false);
    expect(await refused.clearStoredProjectImages()).toBe(false);
  });

  it("aborts a store once a newer clear has replaced its observation", async () => {
    const { fake, storeProjectImage, clearStoredProjectImages } = await load();
    expect(await storeProjectImage(item())).toBe(true);
    // Open first, then arm the store's read of the retained list to bump the generation.
    const original = FakeObjectStore.prototype.getAll;
    const getAll = vi.spyOn(FakeObjectStore.prototype, "getAll").mockImplementation(function (this: FakeObjectStore) {
      void clearStoredProjectImages();
      return original.call(this);
    });
    expect(await storeProjectImage(item())).toBe(false);
    expect(getAll).toHaveBeenCalled();
    expect(fake.transactions.some((transaction) => transaction.aborted)).toBe(true);
    getAll.mockRestore();
  });
});
