// The signing key in the browser's own storage (IndexedDB). It never leaves the phone but as a file
// the user saves.
import { Problem } from "./android.ts";

const [NAME, STORE, KEY] = ["phoecord-android", "keys", "signing"];
export type Bytes = Uint8Array<ArrayBuffer>;

export interface Store {
  read(): Promise<Bytes | null>;
  /** Keeps a key where there is none; false when there is one, which stays. */
  add(key: Bytes): Promise<boolean>;
  /** Puts a key in the place of the one there is. */
  replace(key: Bytes): Promise<void>;
}

function done<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

/** The browser's storage, or null when it has none at all. An error later is never "no key". */
export async function openStore(): Promise<Store | null> {
  let db: IDBDatabase;
  try {
    const open = indexedDB.open(NAME, 1);
    open.onupgradeneeded = () => open.result.createObjectStore(STORE);
    db = await done(open);
  } catch {
    return null;
  }
  const write = async (change: (keys: IDBObjectStore) => IDBRequest) => {
    const work = db.transaction(STORE, "readwrite");
    const kept = new Promise<void>((resolve, reject) => {
      work.oncomplete = () => resolve();
      work.onabort = () => reject(work.error);
    });
    change(work.objectStore(STORE));
    await kept;
    // So that the browser does not clear it by itself when the phone is full. It may say no.
    await navigator.storage?.persist?.().catch(() => false);
  };
  return {
    read: async () => (await done(db.transaction(STORE).objectStore(STORE).get(KEY))) ?? null,
    add: (key) =>
      write((keys) => keys.add(key, KEY)).then(
        () => true,
        (error: unknown) => {
          if ((error as DOMException | null)?.name === "ConstraintError") return false;
          throw error;
        },
      ),
    replace: (key) => write((keys) => keys.put(key, KEY)),
  };
}

/** The user's one signing key, made without a question when the browser has none. */
export class Keys {
  readonly #open: () => Promise<Store | null>;
  readonly #make: () => Promise<Bytes>;
  #store: Promise<Store | null> | null = null;
  /** The key of a browser without storage: it lasts as long as the page. */
  #unkept: Bytes | null = null;
  #asking: Promise<Bytes> | null = null;
  /** This page had to make the key: the browser had none. */
  made = false;

  constructor(open: () => Promise<Store | null>, make: () => Promise<Bytes>) {
    this.#open = open;
    this.#make = make;
  }

  get kept(): boolean {
    return !this.#unkept;
  }

  /** All who ask at once get the same one. */
  get(): Promise<Bytes> {
    this.#asking ??= this.#get().finally(() => (this.#asking = null));
    return this.#asking;
  }

  /** The key that is there already. */
  async old(): Promise<Bytes | null> {
    const store = await this.#opened();
    return store ? storage(store.read()) : this.#unkept;
  }

  async replace(key: Bytes): Promise<void> {
    const store = await this.#opened();
    if (store) await storage(store.replace(key));
    else this.#unkept = key;
    this.made = false;
  }

  #opened() {
    return (this.#store ??= this.#open());
  }

  async #get(): Promise<Bytes> {
    const old = await this.old();
    if (old) return old;
    const key = await this.#make();
    const store = await this.#opened();
    if (!store) this.#unkept = key;
    else if (!(await storage(store.add(key)))) {
      // Another tab was faster.
      const first = await storage(store.read());
      if (!first) throw new Problem("storage", "the key is there and is not");
      return first;
    }
    this.made = true;
    return key;
  }
}

/** With another key the app on the phone can't be updated: a failure stops everything. */
async function storage<T>(work: Promise<T>): Promise<T> {
  try {
    return await work;
  } catch (error) {
    throw new Problem("storage", String(error));
  }
}

/** Whether the browser promised to keep what this site stores. */
export async function willStay(): Promise<boolean> {
  return (await navigator.storage?.persisted?.().catch(() => false)) ?? false;
}
