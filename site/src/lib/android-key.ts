// The signing key in the browser's own storage (IndexedDB). It never leaves the phone but as a file
// the user saves.
const [NAME, STORE, KEY] = ["phoecord-android", "keys", "signing"];

function done<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

async function store(mode: IDBTransactionMode): Promise<IDBObjectStore> {
  const open = indexedDB.open(NAME, 1);
  open.onupgradeneeded = () => open.result.createObjectStore(STORE);
  return (await done(open)).transaction(STORE, mode).objectStore(STORE);
}

export async function storedKey(): Promise<Uint8Array<ArrayBuffer> | null> {
  return (await done((await store("readonly")).get(KEY))) ?? null;
}

export async function storeKey(key: Uint8Array<ArrayBuffer>): Promise<void> {
  const keys = await store("readwrite");
  const kept = new Promise<void>((resolve, reject) => {
    keys.transaction.oncomplete = () => resolve();
    keys.transaction.onabort = () => reject(keys.transaction.error);
  });
  keys.put(key, KEY);
  await kept;
  // So that the browser does not clear it by itself when the phone is full. It may say no.
  await navigator.storage?.persist?.().catch(() => false);
}
